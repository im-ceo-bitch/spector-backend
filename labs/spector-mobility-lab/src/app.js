import {createMapReview} from './maps.js';
import {ru, validLanguage, initialLanguage, rememberLanguage, numberLocale, dateLocale, displayLabel, displayZone, apiMessage} from './locales.js';
import {createEvidence,evidenceEN,evidenceAR} from './evidence.js';
import {createPerformance,perfEN,perfAR} from './performance.js';
import {createExperiment,experimentEN,experimentAR} from './experiment.js';
import {createTwin,twinEN,twinAR} from './twin.js';
import {createStudio,labelsEN,labelsAR} from './studio.js';
import {RECIPE_FORMAT,MAX_RECIPE_BYTES,validateScenario,validateRecipe,parseRecipe,readSetupJSON,sameScenario} from './recipe.js';
import {registryValid,sameRun,evidenceReady,overviewState,overviewMetrics,mapPoint} from './overview.js';
import {active,inspect,configure,progress,catalogValid,generationInput,generatedValid,odMatrix,twinInput,twinConfigValid,twinRates,twinTimes,twinCountKeys,twinStates,spatialNetworkValid,spatialScenarioValid,spatialPlanInput,benchmarkInput,benchmarkVariants,benchmarkMetrics,commercialRates,commercialInput,commercialPlanValid} from './contracts.js';
const $=id=>document.getElementById(id);
const en={
 shortcc:'Overview',shortstudio:'Studio',shorthistory:'Runs',
 "econTitle":"Commercial intelligence","econEnable":"Include horizon economics (SAR)","econAssumptions":"Illustrative cost assumptions","econInputNote":"Hypothetical inputs, not Saudi operator rates. Costs do not change fares, assignments or demand. Use non-overlapping cost categories.","distance_per_km_halalas":"Distance · SAR/km","busy_per_hour_halalas":"Incremental busy time · SAR/h","fleet_per_hour_halalas":"Fleet capacity · SAR/vehicle-h","platform_per_completed_halalas":"Platform cost · SAR/completed trip","low_cost_bps":"Low cost (%)","high_cost_bps":"High cost (%)","econInvalid":"Enter costs between SAR 0 and 1,000 (up to 2 decimals), low 50–100%, high 100–200%.","econNotice":"Synthetic horizon contribution, not actual operating profit. Only completed trips earn modeled fares; interrupted and unfinished movement still incurs modeled costs.","econSeedRange":"All seed outcomes (SAR)","econRangeNote":"Observed seed outcomes and range, not confidence intervals. Each seed models a separate fleet horizon.","econLedger":"Horizon ledger","econSensitivity":"Cost sensitivity","econSensitivityNote":"Same trips, distance and fare snapshot; only modeled costs change. No demand elasticity or forecast.","econEvidence":"Tariff, assumptions and accounting formulas","econLimits":"Distance is prorated linearly through each modeled segment. Idle roaming, offline recovery travel, unmodeled costs and real meter settlement are excluded; street-hail fares use the synthetic app-fare proxy. Busy time includes offers in hybrid mode. Fleet cost covers all vehicles including offline ones. VAT is excluded from contribution.","econGross":"Completed gross fare (SAR)","econNet":"Pre-tax net fare (SAR)","econVat":"Modeled VAT (SAR)","econSupplier":"Supplier share (SAR)","econPlatform":"Platform share (SAR)","econDistance":"Distance cost (SAR)","econBusy":"Busy-time cost (SAR)","econFleet":"Fleet capacity cost (SAR)","econPlatformCost":"Platform cost (SAR)","econSupplierContrib":"Supplier contribution (SAR)","econPlatformContrib":"Platform contribution (SAR)","econCombined":"Combined contribution (SAR)","econCompleted":"Completed journeys","econEmpty":"Empty movement (km)","econOccupied":"Occupied movement (km)","econEmptyShare":"Empty distance share (%)","econUse":"Busy utilization (%)","econOccupiedShare":"Occupied share of fleet time (%)","econGrossPerTrip":"Gross / completed trip (SAR)","econCase":"Cost case","econLow":"Low costs","econBase":"Base costs","econHigh":"High costs","econTariff":"Immutable tariff snapshot","econPlanHash":"Cost plan SHA-256","econTariffHash":"Tariff SHA-256","econFormula":"Accounting basis","econFormulaText":"Gross = net + VAT; net = supplier + platform. Supplier contribution = supplier − distance − busy − fleet. Platform contribution = platform − platform cost. Combined = net − all modeled costs. Aggregate cost = round-half-up(measure × rate × cost factor). Ratios floor; zero denominator = unavailable.","econSelected":"Selected horizon","econRanges":"Min / max paired Spector − greedy (SAR)","econMean":"Mean delta across seeds (SAR)","econLegacy":"Legacy projected fare metrics below use full assigned journeys; they are not horizon contribution.",
 contendedPreset:'Riyadh · controlled contention (synthetic)',benchTitle:'Algorithm Lab',benchEnable:'Run a paired multi-seed benchmark',benchPlan:'Experiment design',benchExplain:'Same workload and constraints for both policies. Consecutive seeds; losses and ties are retained. Sensitivity arms vary one factor at a time; 100% disables an arm.',benchSeeds:'Seed pairs (3–12)',benchDemand:'Demand sensitivity (%)',benchTraffic:'Traffic sensitivity (%)',benchVisits:'Paired logical request visits',benchInvalid:'Invalid benchmark: 3–12 seeds, ≤200,000 paired visits, ≤10,000 vehicles, batch ≤16; valid traffic factors required.',benchArm:'Sensitivity arm',benchSensitivity:'Sensitivity by arm',benchStatsExplain:'Paired Spector − greedy differences. Student-t 95% intervals are conditional on synthetic seeds, not real-world effectiveness.',benchPaired:'Paired statistics',benchBusyNote:'Busy share is diagnostic, not proof of improved economics. Pickup P95 uses assigned/boarded trips; missing pairs are excluded, not zero.',benchPairs:'All seed pairs',benchParity:'Core queue parity',benchObjective:'Joint assignment maximizes feasible matches, then minimizes total pickup ETA, then prioritizes older requests in a tie. These fixtures compare the real Core queue planner and Lab adapter, not live committed trips.',benchBase:'Base',benchDemandArm:'Demand stress',benchTrafficArm:'Traffic stress',benchN:'Comparable pairs',benchCi:'95% interval',benchSd:'Sample SD',benchSigns:'Favorable / tie / unfavorable',benchOffered:'Assigned / offered',benchCompleted:'Completed trips',benchCompletionRate:'Completion rate (%)',benchNoSupply:'No supply',benchPickup:'Pickup P95 (s)',benchBusy:'Busy share (%)',benchRequests:'Requests per seed',benchMean:'Mean delta',benchMode:'Paired benchmark',benchDisclaimer:'Synthetic paired simulation · no actual operator baseline supplied · no claim of a real-world uplift. Both policies share the same scenario and seed in each pair.',benchExperiment:'Experiment SHA-256',benchRoot:'Baseline scenario SHA-256',benchOperator:'Operator baseline',benchOperatorMissing:'Not provided / not compared',benchReference:'Reference baseline version',benchContract:'Core contract',benchObjectiveCard:'Maximum matches',benchObjectiveEta:'Minimum total ETA',benchObjectiveOld:'Age tie-break',benchObjectiveEtaAge:'ETA before age',benchObjectiveNo:'Unreachable exclusion',benchCost:'ETA matrix (seconds; — unavailable)',benchMatches:'Matched',benchTotalEta:'Total pickup ETA (s)',benchWorkload:'Workload / report SHA-256',benchModeProof:'Simulation model',benchUnavailable:'Requires Core-05 matching contract.',benchHigher:'Higher',benchLower:'Lower',benchNeutral:'Higher / tie / lower',

 selectRoutePreset:"Select a route preset to change route source.",
 "spatialPreset": "Riyadh / RUH · pinned road graph", "spatialAvailable": "Riyadh/RUH graph loaded. Other Saudi regions use assumed matrices.", "spatialUnavailable": "Pinned Riyadh graph unavailable. Assumed scenarios remain available.", "spatialTitle": "Riyadh road network", "spatialExplain": "Road distances come from the pinned graph, including local anchor pairs. Demand and traffic factors are synthetic. Anchors are not approved curb locations.", "corridorEnabled": "Stress one directed corridor", "corridorSettings": "Directed travel-time perturbation", "corridorFrom": "From zone", "corridorTo": "To zone", "corridorStart": "First affected phase", "corridorEnd": "Last affected phase", "corridorFactor": "Extra time factor (%)", "spatialEvidence": "Road network & traffic evidence", "matrixExplain": "Rows to columns; includes local anchor pairs. Road distance and phase-adjusted time. Null cells are not served. No live ETA or route geometry implied.", "matrixKind": "Matrix", "pickupMatrix": "Pickup / empty travel", "passengerMatrix": "Passenger ride", "phase": "Phase", "reachableCells": "Reachable road cells", "eligibleCells": "Eligible pickup cells", "corridorEffective": "Effective corridor factor", "spatialInvalid": "Invalid or unavailable pinned spatial plan", "mapHash": "Graph SHA-256", "networkHash": "Road matrix SHA-256", "spatialHash": "Spatial plan SHA-256", "mapRelease": "Map release", "pinnedMode": "Pinned Riyadh/RUH graph", "spatialDisclaimer": "Real pinned road topology · synthetic demand and traffic delay · estimated phase travel time, not live ETA or validated curb access.", "spatialSource": "Pinned road geometry model; synthetic demand and traffic", "no_origin_snap": "No origin snap", "no_destination_snap": "No destination snap", "unreachable": "Unreachable", "invalid_metrics": "Invalid route metrics", "baselineTime": "Static time", "snapOffsets": "Snap offsets (m)", "speedAssumed": "Segments without posted speed", "corridorOff": "No directed stress configured", "corridorActive": "Stress applied only to this directed zone pair during selected phases.", "corridorInactive": "Selected corridor is outside this phase.", "notEligible": "Exceeds pickup limit", "mapLicense": "Map data license",
 "mode": "Simulation mode", "coarse": "Fast comparison", "twinMode": "Detailed hybrid digital twin", "twinParameters": "Hybrid fleet assumptions", "twinDesc": "Street hail and airport curb requests use local FIFO; app requests compete for remaining supply. All rates are synthetic assumptions.", "street_hail_bps": "Street hail (%)", "driver_reject_bps": "Driver rejection (%)", "passenger_cancel_bps": "Pre-pickup cancellation (%)", "pickup_failure_bps": "Pickup failure (%)", "initial_offline_bps": "Initially offline (%)", "offer_seconds": "Offer time (sec)", "patience_seconds": "Pickup patience (sec)", "recovery_seconds": "Recovery time (sec)", "airport_fifo": "Reserve airport curb fleet (RUH/JED/MED/DMM)", "channelCompare": "App and street outcomes", "channelExplain": "Outcomes partition all requests; offers, acceptances and boardings are milestones.", "fleetTimeline": "Fleet timeline", "timelineExplain": "State counts at phase boundaries. Airport idle is a subset of idle. Percentages are shares of fleet time.", "eventTrace": "Vehicle event trace", "traceExplain": "First retained transitions shown (maximum 30 here; up to 256 in JSON). Total events", "twinDisclaimer": "Synthetic discrete-event model · assumed routes · no measured traffic, operator queue rules or economic results. Same demand, failure samples and model inputs for both policies.", "appChannel": "App", "streetChannel": "Street", "offered": "Offers", "boarded": "Boardings", "no_route": "No route", "no_supply": "No eligible vehicle", "driver_rejected": "Driver rejection", "passenger_cancelled": "Passenger cancellation", "pickup_failed": "Pickup failure", "active_at_horizon": "Active at horizon", "idle": "Idle", "offering": "Offer pending", "occupied": "Occupied", "offline": "Offline", "airport_idle": "Airport idle", "virtualSecond": "Virtual second", "vehicleID": "Vehicle", "requestID": "Request", "zone": "Zone", "transition": "Transition", "reason": "Reason", "odHash":"OD stream SHA-256", "twinHash": "Twin SHA-256", "baselineTrace": "Baseline event SHA-256", "spectorTrace": "Spector event SHA-256", "channelTotal": "Total requests", "twinP95": "Boarded p95 wait (sec)", "twinP50": "Boarded p50 wait (sec)", "twinCompletion": "Completion rate (%)", "twinAirportOffers": "Airport FIFO offers", "twinAirportWait": "Mean airport idle wait (sec)", "twinOccupied": "Occupied fleet time (%)", "twinInvalid": "Invalid hybrid twin configuration", "offer_created": "Offer created", "recovered": "Recovered", "passenger_cancelled_before_departure": "Cancelled before departure", "driver_accepted": "Driver accepted", "pickup_failure": "Pickup failure", "passenger_boarded": "Passenger boarded", "trip_completed": "Trip completed", "state_pickup": "En route to pickup", "count_accepted": "Driver acceptances", "count_completed": "Completed",
 generatorTitle:"Saudi scenario generator",generatorDesc:"Choose modeled region and demand pattern. Use the seed, request count, fleet and name above to generate a full 24-hour scenario in Rust.",genRegion:"Region",genProfile:"Demand profile",genTraffic:"Traffic scale (%)",generate:"Generate scenario",genReady:"Server-generated synthetic scenario",genManual:"Manual / legacy synthetic input (no generator attestation)",genDraft:"Parameters changed. Generate again before launch, or reset to a preset.",genError:"Generator response failed validation",genBusy:"Generating…",manualNotice:"Raw JSON applied as manual synthetic input; generator attestation cleared.",hourlyDemand:"Hourly synthetic demand",hourlyDesc:"Exact request allocation, not observed traffic or concurrency.",ast:"AST",odHour:"OD sampling weights by hour",odDesc:"Origin rows, destination columns. Percent of all OD sampling weight; not realized trip counts.",odTraffic:"Assumed travel-time factor",generatorVersion:"Generator version",catalogHash:"Catalog + fare template SHA-256",dataset:"Dataset",sourceClass:"Scenario source",profile:"Profile",region:"Region",modelLicense:"Model source/license",modelAssumptions:"Model assumptions",genMismatch:"Generator catalog unavailable or version mismatch. Legacy presets remain available.",
 skip:'Skip to content',private:'PRIVATE SANDBOX',gateTitle:'Test mobility. Measure what matters.',gateDesc:'Run controlled experiments with the Spector Rust engine. Compare two dispatch policies under the same synthetic Saudi workload.',access:'Access the workspace',tokenDesc:'Enter the operator token from your local Lab service. It is held in memory only.',token:'Lab access token',connect:'Connect to Lab',lock:'Lock',workspace:'WORKSPACE',studio:'Simulation studio',history:'Run registry',report:'Evidence',environment:'ENVIRONMENT',synthetic:'Sandbox · Synthetic data',singleWorker:'One computation at a time',refresh:'Refresh',experiment:'CONTROLLED EXPERIMENT',studioDesc:'Configure a Saudi synthetic workload and compare real engine outputs.',assumed:'Assumed route matrix',configuration:'Configuration',v1:'Schema v1',preset:'Scenario preset',riyadh:'Riyadh · airport & city',jeddah:'Jeddah · Makkah corridor',million:'Riyadh · million logical requests',seed:'Random seed',requests:'Logical requests',fleet:'Fleet vehicles',name:'Run name',scaleDesc:'Changing totals preserves preset proportions using integer allocation. Other assumptions remain unchanged.',advanced:'Inspect / edit exact scenario JSON',json:'Scenario JSON',applyJSON:'Apply JSON',restoreJSON:'Restore editor',launch:'Run experiment',retry:'Retry same submission',reset:'Reset to preset',queueHint:'Runs are queued and stored locally. A repeated submission uses the same run ID until acknowledged.',workload:'Workload preview',zones:'Zones',horizon:'Virtual hours',zoneFleet:'Initial allocation',activeRun:'Selected run',cancel:'Cancel run',viewEvidence:'View evidence',historyDesc:'Durable experiments stored in the dedicated Lab database.',status:'Status',created:'Created (Riyadh)',actions:'Actions',noRuns:'No experiments yet.',reportDesc:'Select a completed experiment to inspect its output.',export:'Export JSON',disclaimer:'Synthetic results · assumed route matrix · modeled economics, not measured operating profit or concurrent users.',comparison:'Policy comparison',metric:'Metric',baseline:'Greedy nearest ETA',delta:'Delta (S − B)',provenance:'Reproducibility',disconnected:'Disconnected',connected:'Connected',degraded:'Connection degraded',connecting:'Connecting…',queued:'Queued',running:'Running',completed:'Completed',cancelled:'Cancelled',failed:'Failed',cancelling:'Cancellation requested',view:'Inspect',remove:'Delete',removeConfirm:'Permanently delete this finished experiment and its evidence? The run ID can no longer be retried idempotently.',removed:'Run deleted',accepted:'Experiment accepted',cancelSent:'Cancellation requested',invalid:'Invalid scenario configuration',jsonDirty:'Apply or restore the edited JSON before launching.',locked:'Session locked. Retrieve previous runs after reconnecting.',reportMismatch:'Report provenance mismatch; evidence hidden.',assigned:'Assigned trips',completedTrips:'Completed by horizon',assignmentRate:'Assignment rate (%)',pickup:'p95 pickup (sec)',emptyKm:'Empty distance (km)',utilization:'Utilization (%)',gross:'Projected gross (SAR)',contribution:'Projected contribution (SAR)',dataMode:'Data mode',engine:'Engine version',build:'Execution build',scenarioHash:'Scenario SHA-256',workloadHash:'Workload SHA-256',runId:'Run ID',submitted:'Submitted build',timeZone:'Time zone',pending:'Submission not acknowledged. Retry the same run ID or lock and inspect history.',invalidToken:'Enter the 64-character hexadecimal Lab token.',network:'Could not reach the Lab service.',cancelConfirm:'Request cooperative cancellation?',unsupported:'Unexpected API version or data mode.',errorUnknown:'Request failed',recordCount:'retained',processed:'processed',unavailable:'Not available',details:'Exact input',refreshing:'Refreshing…',confirmCancel:'Cancel the selected experiment?',noSelected:'No run selected',reportReady:'Evidence ready'
};
const ar={
 shortcc:'الرئيسية',shortstudio:'الاستوديو',shorthistory:'التجارب',
 "econTitle":"التحليل التجاري","econEnable":"إضافة اقتصاديات الفترة (ريال سعودي)","econAssumptions":"افتراضات التكلفة التوضيحية","econInputNote":"مدخلات افتراضية وليست أسعار مشغّل سعودي. لا تغيّر التكلفة الأجرة أو التخصيص أو الطلب. استخدم فئات تكلفة غير متداخلة.","distance_per_km_halalas":"المسافة · ريال/كم","busy_per_hour_halalas":"وقت الانشغال الإضافي · ريال/ساعة","fleet_per_hour_halalas":"سعة الأسطول · ريال/ساعة مركبة","platform_per_completed_halalas":"تكلفة المنصة · ريال/رحلة مكتملة","low_cost_bps":"التكلفة المنخفضة (%)","high_cost_bps":"التكلفة المرتفعة (%)","econInvalid":"أدخل تكلفة بين ٠ و١٠٠٠ ريال (منزلتان عشريتان)، ومنخفضة ٥٠–١٠٠٪ ومرتفعة ١٠٠–٢٠٠٪.","econNotice":"مساهمة افتراضية خلال الفترة وليست ربحاً تشغيلياً فعلياً. تحتسب الأجرة للرحلات المكتملة فقط، وتظل الحركة غير المكتملة أو المتوقفة ذات تكلفة افتراضية.","econSeedRange":"نتائج جميع البذور (ريال)","econRangeNote":"مدى النتائج المرصودة وليس فترة ثقة. كل بذرة تمثل فترة أسطول مستقلة.","econLedger":"سجل الفترة","econSensitivity":"حساسية التكلفة","econSensitivityNote":"نفس الرحلات والمسافة والتعرفة؛ تتغير التكلفة المفترضة فقط. ليست توقعاً ولا نموذج مرونة الطلب.","econEvidence":"التعرفة والافتراضات وصيغ الحساب","econLimits":"تحسب المسافة بنسبة زمنية خطية للمقطع. لا تشمل التجوال الخالي وحركة الاستعادة خارج الخدمة والتكاليف غير الممثلة أو تسوية العداد الفعلية؛ أجرة الشارع تقدير بتعرفة التطبيق الافتراضية. يشمل الانشغال وقت العرض في النموذج الهجين. تكلفة الأسطول تشمل كل المركبات حتى خارج الخدمة. تستبعد الضريبة من المساهمة.","econGross":"إجمالي أجرة الرحلات المكتملة (ريال)","econNet":"صافي الأجرة قبل الضريبة (ريال)","econVat":"الضريبة المفترضة (ريال)","econSupplier":"حصة المورّد (ريال)","econPlatform":"حصة المنصة (ريال)","econDistance":"تكلفة المسافة (ريال)","econBusy":"تكلفة وقت الانشغال (ريال)","econFleet":"تكلفة سعة الأسطول (ريال)","econPlatformCost":"تكلفة المنصة (ريال)","econSupplierContrib":"مساهمة المورّد (ريال)","econPlatformContrib":"مساهمة المنصة (ريال)","econCombined":"المساهمة المجمعة (ريال)","econCompleted":"الرحلات المكتملة","econEmpty":"المسافة الفارغة (كم)","econOccupied":"المسافة مع الركاب (كم)","econEmptyShare":"حصة المسافة الفارغة (%)","econUse":"نسبة الانشغال (%)","econOccupiedShare":"حصة وقت الركاب (%)","econGrossPerTrip":"الإجمالي لكل رحلة مكتملة (ريال)","econCase":"حالة التكلفة","econLow":"تكلفة منخفضة","econBase":"تكلفة أساسية","econHigh":"تكلفة مرتفعة","econTariff":"لقطة التعرفة الثابتة","econPlanHash":"بصمة خطة التكلفة SHA-256","econTariffHash":"بصمة التعرفة SHA-256","econFormula":"أساس المحاسبة","econFormulaText":"الإجمالي = الصافي + الضريبة؛ الصافي = حصة المورد + المنصة. مساهمة المورد = حصته ناقص المسافة والانشغال والأسطول. مساهمة المنصة = حصتها ناقص تكلفتها. المساهمة المجمعة = الصافي ناقص كل التكاليف. تقرّب التكلفة المجمعة لأقرب هللة بعد تطبيق المعامل. تقرّب النسب للأسفل؛ المقام صفر يعني غير متاح.","econSelected":"الفترة المختارة","econRanges":"أدنى / أعلى فرق مزدوج (ريال)","econMean":"متوسط الفرق عبر البذور (ريال)","econLegacy":"المؤشرات الإسقاطية القديمة للرحلات المخصصة كاملة، وليست مساهمة الفترة.",
 contendedPreset:'الرياض · اختبار التنافس الاصطناعي',benchTitle:'مختبر الخوارزميات',benchEnable:'تشغيل مقارنة مزدوجة ببذور متعددة',benchPlan:'تصميم التجربة',benchExplain:'نفس الطلب والقيود لكلتا السياستين. بذور متتالية مع الاحتفاظ بالخسائر والتعادل. كل اختبار حساسية يغيّر عاملًا واحدًا؛ ١٠٠٪ يلغي الاختبار.',benchSeeds:'أزواج البذور (٣–١٢)',benchDemand:'حساسية الطلب (%)',benchTraffic:'حساسية المرور (%)',benchVisits:'زيارات الطلبات المنطقية المزدوجة',benchInvalid:'اختبار غير صالح: ٣–١٢ بذرة، حتى ٢٠٠ ألف زيارة مزدوجة، ١٠ آلاف مركبة، دفعة ≤١٦؛ يجب أن تكون معاملات المرور صالحة.',benchArm:'اختبار الحساسية',benchSensitivity:'الحساسية حسب الاختبار',benchStatsExplain:'الفروق المزدوجة: Spector ناقص الجشع. فواصل ٩٥٪ وفق توزيع t مشروطة بالبذور الاصطناعية، وليست فعالية فعلية.',benchPaired:'الإحصاءات المزدوجة',benchBusyNote:'نسبة الانشغال مقياس تشخيصي وليست دليلاً على تحسين الاقتصاد. زمن الالتقاط P95 للرحلات المعينة أو التي صعد ركابها؛ تستبعد الأزواج المفقودة ولا تحتسب صفراً.',benchPairs:'جميع أزواج البذور',benchParity:'التطابق مع طابور Core',benchObjective:'يزيد التعيين الجماعي عدد المطابقات الممكنة أولاً، ثم يقلل مجموع زمن الالتقاط، ثم يعطي الأولوية للطلبات الأقدم عند التعادل. الاختبارات تقارن مخطط Core الحقيقي ومحوّل المختبر لا الرحلات الفعلية.',benchBase:'الأساسي',benchDemandArm:'ضغط الطلب',benchTrafficArm:'ضغط المرور',benchN:'الأزواج القابلة للمقارنة',benchCi:'فاصل ٩٥٪',benchSd:'الانحراف المعياري',benchSigns:'أفضل / تعادل / أسوأ',benchOffered:'معينة / معروضة',benchCompleted:'الرحلات المكتملة',benchCompletionRate:'معدل الإكمال (%)',benchNoSupply:'لا توجد مركبات',benchPickup:'زمن الالتقاط P95 (ث)',benchBusy:'نسبة الانشغال (%)',benchRequests:'الطلبات لكل بذرة',benchMean:'متوسط الفرق',benchMode:'مقارنة مزدوجة',benchDisclaimer:'محاكاة مزدوجة اصطناعية · لا توجد مقارنة مع مشغّل فعلي · لا ادعاء بتحسن فعلي. السياستان تستخدمان نفس السيناريو والبذرة.',benchExperiment:'بصمة التجربة SHA-256',benchRoot:'بصمة السيناريو الأساسي',benchOperator:'سياسة المشغّل المرجعية',benchOperatorMissing:'لم تُوفّر / لم تُقارن',benchReference:'إصدار السياسة المرجعية',benchContract:'عقد Core',benchObjectiveCard:'أقصى عدد مطابقات',benchObjectiveEta:'أقل مجموع للزمن',benchObjectiveOld:'الأقدم عند التعادل',benchObjectiveEtaAge:'الزمن قبل العمر',benchObjectiveNo:'استبعاد غير الممكن',benchCost:'مصفوفة الزمن (ثوانٍ؛ — غير متاح)',benchMatches:'المطابقات',benchTotalEta:'مجموع زمن الالتقاط (ث)',benchWorkload:'بصمة الطلبات والتقرير',benchModeProof:'نموذج المحاكاة',benchUnavailable:'يتطلب عقد المطابقة Core-05.',benchHigher:'أعلى',benchLower:'أقل',benchNeutral:'أعلى / تعادل / أقل',

 selectRoutePreset:"اختر سيناريو لتغيير مصدر المسارات.",
 "spatialPreset": "الرياض / RUH · شبكة طرق مثبتة", "spatialAvailable": "تم تحميل شبكة الرياض والمطار. تستخدم المناطق الأخرى مصفوفات مفترضة.", "spatialUnavailable": "شبكة الرياض المثبتة غير متاحة. السيناريوهات المفترضة متاحة.", "spatialTitle": "شبكة طرق الرياض", "spatialExplain": "تأتي المسافات من الشبكة المثبتة بما فيها أزواج النقاط المحلية. الطلب ومعاملات الازدحام اصطناعية. النقاط ليست مواقع تحميل معتمدة.", "corridorEnabled": "اختبار ضغط ممر باتجاه واحد", "corridorSettings": "تعديل زمن السفر باتجاه واحد", "corridorFrom": "من المنطقة", "corridorTo": "إلى المنطقة", "corridorStart": "أول مرحلة متأثرة", "corridorEnd": "آخر مرحلة متأثرة", "corridorFactor": "معامل الزمن الإضافي (%)", "spatialEvidence": "أدلة شبكة الطرق والازدحام", "matrixExplain": "من الصف إلى العمود بما في ذلك النقاط المحلية. المسافة وزمن المرحلة المقدّر. لا تُخدم الخلايا الفارغة. ليست أزمنة وصول آنية أو هندسة مسارات.", "matrixKind": "المصفوفة", "pickupMatrix": "الالتقاط / السير دون راكب", "passengerMatrix": "رحلة الراكب", "phase": "المرحلة", "reachableCells": "خلايا طرق قابلة للوصول", "eligibleCells": "خلايا التقاط مؤهلة", "corridorEffective": "معامل الممر الفعلي", "spatialInvalid": "خطة شبكة مثبتة غير صالحة أو غير متاحة", "mapHash": "بصمة الشبكة SHA-256", "networkHash": "بصمة مصفوفة الطرق", "spatialHash": "بصمة الخطة المكانية", "mapRelease": "إصدار الخريطة", "pinnedMode": "شبكة الرياض والمطار المثبتة", "spatialDisclaimer": "شبكة طرق مثبتة · طلب وتأخير اصطناعيان · زمن سفر مقدّر، وليس وصولاً آنياً أو موقع تحميل معتمداً.", "spatialSource": "نموذج شبكة طرق مثبتة؛ طلب وازدحام اصطناعيان", "no_origin_snap": "لا توجد نقطة منشأ", "no_destination_snap": "لا توجد نقطة وجهة", "unreachable": "غير قابل للوصول", "invalid_metrics": "مقاييس مسار غير صالحة", "baselineTime": "الزمن الأساسي", "snapOffsets": "إزاحة النقاط (م)", "speedAssumed": "مقاطع دون سرعة معلنة", "corridorOff": "لم يحدد ضغط ممر", "corridorActive": "يطبّق الضغط على هذا الاتجاه فقط خلال المراحل المحددة.", "corridorInactive": "الممر المحدد خارج هذه المرحلة.", "notEligible": "يتجاوز حد الالتقاط", "mapLicense": "ترخيص بيانات الخرائط",
 "mode": "وضع المحاكاة", "coarse": "مقارنة سريعة", "twinMode": "توأم رقمي هجين مفصّل", "twinParameters": "افتراضات الأسطول الهجين", "twinDesc": "تستخدم طلبات الشارع والمطار طابور المركبات المحلي، وتتنافس طلبات التطبيق على المركبات المتبقية. جميع النسب افتراضات اصطناعية.", "street_hail_bps": "طلبات الشارع (%)", "driver_reject_bps": "رفض السائق (%)", "passenger_cancel_bps": "الإلغاء قبل الالتقاط (%)", "pickup_failure_bps": "فشل الالتقاط (%)", "initial_offline_bps": "غير متصل عند البداية (%)", "offer_seconds": "وقت العرض (ث)", "patience_seconds": "مهلة الالتقاط (ث)", "recovery_seconds": "وقت التعافي (ث)", "airport_fifo": "حجز أسطول المطار (RUH/JED/MED/DMM)", "channelCompare": "نتائج التطبيق والشارع", "channelExplain": "تقسم النتائج جميع الطلبات؛ العروض والقبول والصعود مراحل متتابعة.", "fleetTimeline": "الخط الزمني للأسطول", "timelineExplain": "حالات المركبات عند حدود المراحل. المركبات الحرة في المطار جزء من الإجمالي. النسب من زمن الأسطول.", "eventTrace": "سجل أحداث المركبات", "traceExplain": "أول التحولات المحفوظة (٣٠ هنا و٢٥٦ في JSON). إجمالي الأحداث", "twinDisclaimer": "نموذج أحداث اصطناعي · مسارات مفترضة · لا يمثل المرور المقاس أو قواعد المشغل أو نتائج اقتصادية. نفس الطلب والعينات والمدخلات للسياستين.", "appChannel": "التطبيق", "streetChannel": "الشارع", "offered": "العروض", "boarded": "الصعود", "no_route": "لا يوجد مسار", "no_supply": "لا توجد مركبة مؤهلة", "driver_rejected": "رفض السائق", "passenger_cancelled": "إلغاء الراكب", "pickup_failed": "فشل الالتقاط", "active_at_horizon": "نشطة عند نهاية الفترة", "idle": "حرة", "offering": "عرض معلق", "state_pickup": "في طريق الالتقاط", "occupied": "مشغولة", "offline": "غير متصلة", "airport_idle": "حرة في المطار", "virtualSecond": "الثانية الافتراضية", "vehicleID": "المركبة", "requestID": "الطلب", "zone": "المنطقة", "transition": "التحول", "reason": "السبب", "odHash":"بصمة تدفق المنشأ والوجهة", "twinHash": "بصمة التوأم SHA-256", "baselineTrace": "بصمة أحداث المرجع", "spectorTrace": "بصمة أحداث Spector", "channelTotal": "إجمالي الطلبات", "twinP95": "انتظار الصعود p95 (ث)", "twinP50": "انتظار الصعود p50 (ث)", "twinCompletion": "معدل الإكمال (%)", "twinAirportOffers": "عروض طابور المطار", "twinAirportWait": "متوسط انتظار المركبة في المطار (ث)", "twinOccupied": "زمن الإشغال (%)", "twinInvalid": "إعداد التوأم الهجين غير صالح", "offer_created": "إنشاء العرض", "recovered": "تم التعافي", "passenger_cancelled_before_departure": "إلغاء قبل الانطلاق", "driver_accepted": "قبول السائق", "pickup_failure": "فشل الالتقاط", "passenger_boarded": "صعود الراكب", "trip_completed": "اكتمال الرحلة", "count_accepted": "قبول السائق", "count_completed": "المكتملة",
 generatorTitle:"مولّد السيناريوهات السعودية",generatorDesc:"اختر المنطقة ونمط الطلب. استخدم البذرة وعدد الطلبات والأسطول والاسم أعلاه لإنشاء سيناريو كامل لمدة ٢٤ ساعة في Rust.",genRegion:"المنطقة",genProfile:"نمط الطلب",genTraffic:"معامل الازدحام (%)",generate:"إنشاء السيناريو",genReady:"سيناريو اصطناعي مولّد على الخادم",genManual:"مدخل اصطناعي يدوي / سابق (دون إثبات المولّد)",genDraft:"تغيرت المعلمات. أعد الإنشاء قبل التشغيل أو استعد سيناريو جاهزاً.",genError:"تعذر التحقق من استجابة المولّد",genBusy:"جارٍ الإنشاء…",manualNotice:"طُبّقت بيانات JSON كمدخل اصطناعي يدوي؛ أزيل إثبات المولّد.",hourlyDemand:"الطلب الاصطناعي لكل ساعة",hourlyDesc:"توزيع دقيق للطلبات، وليس حركة مرور أو تزامناً مقاساً.",ast:"توقيت السعودية",odHour:"أوزان أخذ عينات المنشأ والوجهة حسب الساعة",odDesc:"الصفوف للمنشأ والأعمدة للوجهة. نسبة من جميع أوزان العينات؛ وليست أعداد الرحلات المنفذة.",odTraffic:"معامل زمن السفر المفترض",generatorVersion:"إصدار المولّد",catalogHash:"بصمة الدليل ونموذج الأجرة SHA-256",dataset:"مجموعة البيانات",sourceClass:"مصدر السيناريو",profile:"النمط",region:"المنطقة",modelLicense:"مصدر النموذج / الترخيص",modelAssumptions:"افتراضات النموذج",genMismatch:"دليل المولّد غير متاح أو الإصدار غير مطابق. السيناريوهات السابقة متاحة.",
 skip:'انتقل إلى المحتوى',private:'بيئة اختبار خاصة',gateTitle:'اختبر التنقل. قِس ما يهم.',gateDesc:'شغّل تجارب مضبوطة بمحرك Spector المكتوب بلغة Rust. قارن سياستين للتوزيع على نفس بيانات الطلب السعودية الاصطناعية.',access:'الدخول إلى مساحة العمل',tokenDesc:'أدخل رمز المشغّل من خدمة المختبر المحلية. يُحفظ في الذاكرة فقط.',token:'رمز دخول المختبر',connect:'الاتصال بالمختبر',lock:'قفل',workspace:'مساحة العمل',studio:'استوديو المحاكاة',history:'سجل التجارب',report:'الأدلة',environment:'البيئة',synthetic:'بيئة اختبار · بيانات اصطناعية',singleWorker:'عملية حسابية واحدة في كل مرة',refresh:'تحديث',experiment:'تجربة مضبوطة',studioDesc:'اضبط طلباً سعودياً اصطناعياً وقارن مخرجات المحرك الفعلية.',assumed:'مصفوفة مسارات مفترضة',configuration:'الإعدادات',v1:'المخطط ١',preset:'سيناريو جاهز',riyadh:'الرياض · المطار والمدينة',jeddah:'جدة · ممر مكة',million:'الرياض · مليون طلب منطقي',seed:'البذرة العشوائية',requests:'الطلبات المنطقية',fleet:'مركبات الأسطول',name:'اسم التجربة',scaleDesc:'يحافظ تعديل الإجماليات على نسب السيناريو بتوزيع الأعداد الصحيحة. تبقى الافتراضات الأخرى دون تغيير.',advanced:'عرض / تعديل بيانات JSON الدقيقة',json:'بيانات السيناريو JSON',applyJSON:'تطبيق JSON',restoreJSON:'استعادة المحرر',launch:'تشغيل التجربة',retry:'إعادة نفس الطلب',reset:'استعادة السيناريو',queueHint:'تُصفّ التجارب وتُحفظ محلياً. تستخدم إعادة الإرسال معرف التجربة نفسه حتى التأكيد.',workload:'معاينة الطلب',zones:'المناطق',horizon:'الساعات الافتراضية',zoneFleet:'التوزيع الأولي',activeRun:'التجربة المحددة',cancel:'إلغاء التجربة',viewEvidence:'عرض الأدلة',historyDesc:'تجارب محفوظة في قاعدة بيانات المختبر المنفصلة.',status:'الحالة',created:'وقت الإنشاء (الرياض)',actions:'الإجراءات',noRuns:'لا توجد تجارب بعد.',reportDesc:'اختر تجربة مكتملة لفحص نتائجها.',export:'تصدير JSON',disclaimer:'نتائج اصطناعية · مصفوفة مسارات مفترضة · اقتصاد نموذجي، وليس أرباحاً تشغيلية مقاسة أو مستخدمين متزامنين.',comparison:'مقارنة السياسات',metric:'المؤشر',baseline:'أقرب زمن وصول',delta:'الفرق (S − B)',provenance:'قابلية إعادة الإنتاج',disconnected:'غير متصل',connected:'متصل',degraded:'اتصال متعثر',connecting:'جارٍ الاتصال…',queued:'في الانتظار',running:'قيد التشغيل',completed:'مكتمل',cancelled:'ملغى',failed:'فشل',cancelling:'طلب الإلغاء',view:'فحص',remove:'حذف',removeConfirm:'حذف هذه التجربة المكتملة وأدلتها نهائياً؟ لن يكون تكرار معرفها آمناً بعد الحذف.',removed:'تم حذف التجربة',accepted:'تم قبول التجربة',cancelSent:'تم طلب الإلغاء',invalid:'إعداد سيناريو غير صالح',jsonDirty:'طبّق JSON المعدل أو استعده قبل التشغيل.',locked:'تم قفل الجلسة. استرجع التجارب بعد إعادة الاتصال.',reportMismatch:'عدم تطابق مصدر التقرير؛ تم إخفاء الأدلة.',assigned:'الرحلات المعيّنة',completedTrips:'المكتملة خلال الفترة',assignmentRate:'معدل التعيين (%)',pickup:'زمن الالتقاط p95 (ث)',emptyKm:'المسافة الفارغة (كم)',utilization:'الاستغلال (%)',gross:'الإيراد الإجمالي المتوقع (ر.س)',contribution:'المساهمة المتوقعة (ر.س)',dataMode:'نوع البيانات',engine:'إصدار المحرك',build:'نسخة التنفيذ',scenarioHash:'بصمة السيناريو SHA-256',workloadHash:'بصمة الطلب SHA-256',runId:'معرف التجربة',submitted:'نسخة الإرسال',timeZone:'المنطقة الزمنية',pending:'لم يتم تأكيد الإرسال. أعد نفس الطلب أو اقفل الجلسة وافحص السجل.',invalidToken:'أدخل رمز المختبر من ٦٤ خانة سداسية.',network:'تعذر الوصول إلى خدمة المختبر.',cancelConfirm:'طلب الإلغاء التعاوني؟',unsupported:'إصدار API أو نوع بيانات غير متوقع.',errorUnknown:'فشل الطلب',recordCount:'محفوظة',processed:'تمت معالجتها',unavailable:'غير متاح',details:'المدخلات الدقيقة',refreshing:'جارٍ التحديث…',confirmCancel:'إلغاء التجربة المحددة؟',noSelected:'لم تُحدد تجربة',reportReady:'الأدلة جاهزة'
};
Object.assign(en,{
  deltaLabel:'Difference', pairedCI:'95% paired interval', missingMeasure:'No measurement', noChange:'Unchanged', sampleSize:'Paired observations',
  cc:'Command Center', studio:'Scenario Studio', welcome:'Mobility Lab', cityLabel:'Riyadh',
  gateIntro:'Compare dispatch strategies under the same synthetic demand.',
  access:'Connect to Lab', connect:'Open workspace', tokenDesc:'Use the access token from your private Lab server. It stays in this tab until you lock it.',
  engineTitle:'Lab engine', darkTheme:'Dark mode', dismissMessage:'Dismiss', stale:'Last known data · refresh failed',
  newRun:'New experiment', allocation:'Initial fleet', mapTab:'Map', listTab:'List', runDetails:'Run details',
  recent:'Recent experiments', seeAll:'View all', trips:'Completed rides', wait:'Pickup P95', rate:'Completion rate',
  cancelledCount:'Passenger cancellations', unserved:'No eligible vehicle', emptyDistance:'Empty distance',
  secondsShort:'s', kmShort:'km', percentShort:'%', points:'pp', vsBase:'Base', direction:'Spector vs nearest ETA',
  p95Boarded:'P95 for boarded riders', p95Assigned:'P95 for assigned riders', baseOnly:'Base arm · paired means per seed',
  firstRun:'Open Scenario Studio to configure your first experiment.', loadingRun:'Loading experiment…',
  detailFailed:'Could not load the selected result.', synthetic:'Synthetic data', singleWorker:'One run at a time',
  requests:'Logical requests',horizon:'Virtual hours',seed:'Seed',history:'Run registry',viewEvidence:'View evidence'
});
Object.assign(ar,{
  deltaLabel:'الفرق', pairedCI:'فاصل الثقة المقترن ٩٥٪', missingMeasure:'لا توجد قياسات', noChange:'دون تغيير', sampleSize:'الأزواج المقاسة',
  cc:'مركز التحكم',studio:'استوديو السيناريوهات', welcome:'مختبر التنقّل', cityLabel:'الرياض',
  gateIntro:'قارن استراتيجيات توزيع الرحلات في ظلّ الطلب الافتراضي نفسه.',
  access:'الاتصال بالمختبر',connect:'فتح مساحة العمل',tokenDesc:'استخدم رمز الدخول من خادم المختبر الخاص. يبقى الرمز في ذاكرة علامة التبويب حتى تقفلها.',
  engineTitle:'محرك المختبر',darkTheme:'الوضع الداكن',dismissMessage:'إغلاق',stale:'آخر بيانات متاحة · تعذر التحديث',
  newRun:'تجربة جديدة',allocation:'توزيع الأسطول عند البداية',mapTab:'خريطة',listTab:'قائمة',runDetails:'تفاصيل التجربة',
  recent:'أحدث التجارب',seeAll:'عرض الكل',trips:'الرحلات المكتملة',wait:'زمن الوصول P95',rate:'نسبة الإكمال',
  cancelledCount:'إلغاءات الركاب',unserved:'لا توجد سيارة مناسبة',emptyDistance:'المسافة دون ركاب',
  secondsShort:'ث',kmShort:'كم',percentShort:'٪',points:'نقطة مئوية',vsBase:'الأساس',direction:'مقارنة Spector بأقرب سيارة زمنياً',
  p95Boarded:'المئين ٩٥ لمن ركبوا السيارة',p95Assigned:'المئين ٩٥ لمن خُصصت لهم سيارة',baseOnly:'الحالة الأساسية · متوسطات مقترنة لكل بذرة',
  firstRun:'افتح استوديو السيناريوهات لإعداد تجربتك الأولى.',loadingRun:'جارٍ تحميل التجربة…',detailFailed:'تعذّر تحميل نتيجة التجربة المحددة.',
  synthetic:'بيانات محاكاة',singleWorker:'تجربة واحدة في كل مرة',requests:'الطلبات المنطقية',horizon:'ساعات المحاكاة',seed:'البذرة',
  history:'سجل التجارب',viewEvidence:'عرض الأدلة'
});
Object.assign(en,labelsEN,twinEN,experimentEN,perfEN,evidenceEN);Object.assign(ar,labelsAR,twinAR,experimentAR,perfAR,evidenceAR);
Object.assign(en,{languageLabel:'Language'});Object.assign(ar,{languageLabel:'لغة الواجهة'});
const dictionaries={en,ar,ru};
const s={day:false,presetKey:'riyadh-airport',lang:initialLanguage(),token:null,epoch:0,abort:null,config:null,base:null,preset:null,scenario:null,dirty:false,formValid:false,view:'overview',selected:null,detail:null,runs:[],pending:null,busy:false,poll:null,polling:false,presetSeq:0,detailSeq:0,mutation:0,catalog:null,generation:null,genDraft:false,generating:false,genSeq:0,nameTouched:false};
let benchRenderedKey='',econRenderedKey='';
const tr=k=>dictionaries[s.lang][k]||en[k]||k;
const fmt=n=>Number.isFinite(n)?new Intl.NumberFormat(numberLocale(s.lang),{maximumFractionDigits:2}).format(n):'—';
const date=n=>Number.isFinite(n)?new Intl.DateTimeFormat(dateLocale(s.lang),{dateStyle:'short',timeStyle:'short',timeZone:'Asia/Riyadh'}).format(new Date(n)):'—';
const text=(id,v)=>{const node=$(id);const value=String(v??'');if(node.textContent!==value)node.textContent=value;};
function el(tag,content,cls){
  const e=document.createElement(tag); if(content!==undefined)e.textContent=String(content);if(cls)e.className=cls;return e;
}
function feedback(message,error=false){text('feedback-message',message);$('feedback').dataset.error=String(error);$('feedback').hidden=false;}
function status(key){text('connection',tr(key));$('connection-dot').className='dot '+(key==='connected'?'connected':key==='degraded'?'error':'');$('connection').dataset.key=key;}
function translate(){
  document.documentElement.lang=s.lang;document.documentElement.dir=s.lang==='ar'?'rtl':'ltr';
  document.querySelectorAll('[data-i]').forEach(e=>e.textContent=tr(e.dataset.i));
  $('language').value=s.lang;
  localizeShell();mapReview.render();
  status($('connection').dataset.key||'disconnected');renderGeneratorOptions();render();
}
class ApiError extends Error{constructor(status,code,message){super(message);this.status=status;this.code=code;}}
async function request(path,opts={}){
  if(!s.token||!s.abort)throw new ApiError(401,'unauthorized',tr('disconnected'));
  const epoch=s.epoch;
  const headers={Authorization:'Bearer '+s.token,...(opts.body?{'Content-Type':'application/json'}:{})};
  let r;
  try{r=await fetch('/v1/lab'+path,{...opts,headers,credentials:'omit',cache:'no-store',signal:AbortSignal.any([s.abort.signal,AbortSignal.timeout(12000)])});}
  catch(e){if(epoch!==s.epoch)throw new DOMException('Session ended','AbortError');throw new ApiError(0,'network',tr('network'));}
  if(epoch!==s.epoch)throw new DOMException('Session ended','AbortError');
  if(r.status===401){disconnect(false);throw new ApiError(401,'unauthorized',tr('invalidToken'));}
  if(r.status===204)return null;
  let body;try{body=await r.json();}catch{throw new ApiError(r.status,'invalid_response',tr('errorUnknown'));}
  if(epoch!==s.epoch)throw new DOMException('Session ended','AbortError');
  if(!r.ok)throw new ApiError(r.status,body?.code||'error',apiMessage(s.lang,body?.code,body?.message,tr('errorUnknown')));
  return body;
}
function onError(e){if(e?.name!=='AbortError')feedback(e?.message||tr('errorUnknown'),true);}
function disconnect(notify=true){
  mapReview.reset();center.reset();monitor.reset();experiments.reset();player.reset();studio.reset();reviewed=null;s.day=false;s.custom=false;s.presetKey='riyadh-airport';
  $('metric-dialog').close();
  for(const id of ['metric-rows','metric-context','metric-result','metric-interval'])$(id).replaceChildren();
  s.epoch++;s.abort?.abort();clearTimeout(s.poll);formLoad=false;
  Object.assign(s,{token:null,abort:null,config:null,base:null,preset:null,scenario:null,dirty:false,formValid:false,selected:null,detail:null,runs:[],pending:null,busy:false,poll:null,polling:false,catalog:null,generation:null,genDraft:false,generating:false,nameTouched:false});
  $('token').value='';$('scenario-json').value='';$('scenario-name').value='';$('workspace').hidden=true;$('gate').hidden=false;$('lock').hidden=true;$('connect').disabled=false;
  HTMLFormElement.prototype.reset.call($('scenario-form'));
  for(const node of document.querySelectorAll('#workspace tbody,#workspace thead[id],#report-body .metrics-grid,#workspace dl'))node.replaceChildren();
  for(const id of ['cc-message','cc-explain','cc-method','bench-arm','bench-arm-info','bench-parity-cases','bench-pair-metric',
    'econ-arm','econ-seed','trace-caption','twin-state-summary','spatial-phase','spatial-corridor-info','spatial-reachable',
    'spatial-eligible','spatial-traffic','spatial-effective','hour-grid','od-hour','catalog-label','od-traffic','corridor-from',
    'corridor-to','corridor-start','corridor-end','gen-region','gen-profile','feedback-message'])$(id).replaceChildren();
  corridorKey='';$('feedback').hidden=true;
  status('disconnected');render();if(notify)feedback(tr('locked'));$('token').focus();
}
async function connect(event){
  event.preventDefault();
  const token=$('token').value.trim();$('token').value='';
  if(!/^[0-9a-fA-F]{64}$/.test(token)){feedback(tr('invalidToken'),true);return;}
  s.epoch++;s.abort?.abort();s.abort=new AbortController();s.token=token;const epoch=s.epoch;
  $('connect').disabled=true;status('connecting');
  try{
    const c=await request('/config');
    if(c.api_version!==1||c.runtime_mode!=='sandbox'||c.scenario_kind!=='assumed')throw new Error(tr('unsupported'));
    s.config=c;
    if(commercialPlanValid(c.commercial?.defaults)){for(const k of [...commercialRates,"low_cost_bps","high_cost_bps"])$("econ-"+k).value=(c.commercial.defaults[k]/100).toFixed(2);}
    for(const value of ['riyadh-spatial','riyadh-contention'])$('preset').querySelector('option[value="'+value+'"]')?.remove();
    if(c.spatial?.available===true&&spatialNetworkValid(c.spatial.network)){
      for(const [value,key] of [['riyadh-spatial','spatialPreset'],['riyadh-contention','contendedPreset']]){if(!c.presets?.includes(value))continue;const o=el('option',tr(key));o.value=value;o.dataset.i=key;$('preset').append(o);}
    }
    $('preset').value='riyadh-airport';
    $('corridor-enabled').checked=false;
    $('simulation-mode').value='coarse';$('bench-enabled').checked=false;
    if(c.twin?.version===1&&twinConfigValid(c.twin.defaults)){
      for(const k of twinRates)$('twin-'+k).value=c.twin.defaults[k]/100;
      for(const k of twinTimes)$('twin-'+k).value=c.twin.defaults[k];
      $('twin-airport_fifo').checked=c.twin.defaults.airport_fifo;
    }
    $('gate').hidden=true;$('workspace').hidden=false;$('lock').hidden=false;status('connected');
    setView('overview');await loadPreset();if(epoch!==s.epoch)return;
    if(c.generator){try{await loadCatalog(epoch);}catch(e){if(epoch===s.epoch)feedback(tr('genMismatch'),true);}}
    if(epoch!==s.epoch)return;
    await poll(epoch);
  }catch(e){if(epoch===s.epoch)disconnect(false);onError(e);}
  finally{if(epoch===s.epoch)$('connect').disabled=false;}
}
function setView(view){
  if(s.view==='report'&&view!=='report')center.leave();
  if(s.view==='performance'&&view!=='performance')monitor.leave();
  if(s.view==='twin'&&view!=='twin')player.leave();
  s.view=view;for(const v of ['overview','studio','twin','experiment','performance','history','report','maps'])$(v+'-view').hidden=v!==view;
  document.querySelectorAll('[data-view]').forEach(b=>{const selected=b.dataset.view===view;b.classList.toggle('active',selected);if(selected)b.setAttribute('aria-current','page');else b.removeAttribute('aria-current');});
  if(view==='report')renderReport();
  if(view==='maps')mapReview.render();
  if(view==='studio')studio.mapMode();
  if(view==='twin')player.render();
  if(view==='experiment')experiments.render();
  if(view==='performance')monitor.render();
  if(view!=='overview'&&$('metric-dialog').open)$('metric-dialog').close();
  if(view==='overview'){overviewKey='';renderOverview();}
  const title=$(view+'-view').querySelector('h1');
  title.tabIndex=-1;title.focus({preventScroll:true});window.scrollTo(0,0);
}
const pinnedScenario=scenario=>spatialScenarioValid(scenario,s.config?.spatial?.network);
const inspectScenario=scenario=>inspect(scenario,pinnedScenario(scenario));
function formInputs(scenario){
  const v=inspectScenario(scenario);$('seed').value=scenario.seed;$('fleet').value=v.fleet;$('requests').value=v.requests;$('scenario-name').value=scenario.name;
  $('scenario-json').value=JSON.stringify(scenario,null,2);s.dirty=false;s.formValid=true;
}
let formLoad=false;
async function loadPreset(){
  if(s.pending||s.generating||formLoad||studio.edited||s.dirty)return;
  const epoch=s.epoch,seq=++s.presetSeq,key=$('preset').value;
  const previous={valid:s.formValid,source:s.custom?'custom':s.presetKey};
  formLoad=true;s.formValid=false;render();
  try{
    const preset=await request('/presets/'+encodeURIComponent(key));
    if(epoch!==s.epoch||seq!==s.presetSeq)return;
    validateScenario(preset,s.config?.spatial?.network);
    studio.clearPhase();s.day=false;s.custom=false;s.presetKey=key;
    $('corridor-enabled').checked=false;
    s.preset=structuredClone(preset);s.base=structuredClone(preset);s.scenario=preset;s.generation=null;s.genDraft=false;s.nameTouched=false;formInputs(preset);
  }catch(e){if(epoch===s.epoch&&seq===s.presetSeq){$('preset').value=previous.source;s.formValid=previous.valid;onError(e);}}
  finally{if(epoch===s.epoch&&seq===s.presetSeq){formLoad=false;render();}}
}
async function loadCatalog(epoch){
  const payload=await request('/scenarios/catalog');
  if(epoch!==s.epoch)return;
  if(!catalogValid(payload,s.config.generator))throw new Error(tr('genMismatch'));
  s.catalog=payload.catalog;renderGeneratorOptions();renderControls();
}
function localized(item){return s.lang==='ar'?item.name_ar:displayLabel(item.name_en,s.lang);}
function fillOptions(node,items,preferred){
  node.replaceChildren();
  for(const item of items){const o=el('option',localized(item));o.value=item.id;node.append(o);}
  if(items.some(x=>x.id===preferred))node.value=preferred;
}
function renderGeneratorOptions(){
  if(!s.catalog)return;
  const region=$('gen-region'),profile=$('gen-profile');
  const oldRegion=region.value,oldProfile=profile.value;
  fillOptions(region,s.catalog.regions,oldRegion);
  const r=s.catalog.regions.find(x=>x.id===region.value);
  fillOptions(profile,s.catalog.profiles.filter(x=>x.id!=='pilgrimage_stress'||r?.pilgrimage_profile),oldProfile);
}
function restoreGeneratorInputs(){
  if(!s.generation)return;
  const i=s.generation.reference.input;
  $('gen-region').value=i.region;renderGeneratorOptions();$('gen-profile').value=i.profile;$('gen-traffic').value=i.traffic_scale_bps/100;
}
function genChanged(){
  if(!s.day)return;
  s.genDraft=true;s.formValid=false;
  if(!s.nameTouched){
    const r=s.catalog.regions.find(x=>x.id===$('gen-region').value),p=s.catalog.profiles.find(x=>x.id===$('gen-profile').value);
    $('scenario-name').value=r.name_en+' · '+p.name_en;
  }
  renderPreview();renderControls();
}
async function generateScenario(){
  if(!s.day||s.pending||!s.catalog||s.generating||s.dirty||formLoad)return;
  let input;
  try{
    const region=s.catalog.regions.find(r=>r.id===$('gen-region').value),profile=s.catalog.profiles.find(p=>p.id===$('gen-profile').value);
    const name=s.nameTouched?$('scenario-name').value:(region.name_en+' · '+profile.name_en);
    input=generationInput({name,seed:$('seed').value,requests:$('requests').value,fleet:$('fleet').value,
    region:$('gen-region').value,profile:$('gen-profile').value,traffic:$('gen-traffic').value});}
  catch{feedback(tr($('gen-traffic').validity.valid?'checkForm':'dayScale'),true);return;}
  const epoch=s.epoch,seq=++s.genSeq;s.generating=true;renderControls();
  try{
    const result=await request('/scenarios/generate',{method:'POST',body:JSON.stringify(input)});
    if(epoch!==s.epoch||seq!==s.genSeq)return;
    if(!generatedValid(result,input,s.config.generator))throw new Error(tr('genError'));
    validateScenario(result.scenario);studio.clearPhase();
    // Keep the server's exact scenario, never rebuild its OD or tariff client-side.
    s.base=structuredClone(result.scenario);s.scenario=result.scenario;s.generation=result.generation;
    s.genDraft=false;formInputs(result.scenario);render();
  }catch(e){if(epoch===s.epoch)onError(e);}
  finally{if(epoch===s.epoch&&seq===s.genSeq){s.generating=false;renderControls();}}
}
let drawnDemandKey='';
function renderDemand(v){
  const valid=!!v&&!!s.generation;
  $('demand-panel').hidden=!valid;
  if(!valid){drawnDemandKey='';return;}
  const key=s.generation.scenario_sha256+'|'+s.lang;
  if(drawnDemandKey===key)return;
  const select=$('od-hour'),selected=select.value;
  select.replaceChildren();
  for(let h=0;h<s.scenario.phases.length;h++){
    const option=el('option',String(h).padStart(2,'0')+':00 · '+tr('ast'));
    option.value=String(h);select.append(option);
  }
  if(selected)select.value=selected;
  text('catalog-label',tr('catalogHash')+': '+s.generation.reference.catalog_sha256);
  drawnDemandKey=key;renderOD();
}
function renderOD(){
  if(!s.generation||!s.scenario||s.genDraft)return;
  const hour=Number($('od-hour').value),matrix=odMatrix(s.scenario,hour);
  const head=$('od-head'),body=$('od-body'),names=s.scenario.zones.map(z=>z.id);
  const h=el('tr');h.append(el('th','↘'));
  for(const name of names){const th=el('th',name);th.scope='col';h.append(th);}
  head.replaceChildren(h);body.replaceChildren();
  const max=Math.max(...matrix.flat());
  for(let i=0;i<matrix.length;i++){
    const row=el('tr'),th=el('th',names[i]);th.scope='row';row.append(th);
    for(const value of matrix[i]){const td=el('td',fmt(value)+'%');td.dataset.high=String(value===max);row.append(td);}
    body.append(row);
  }
  text('od-traffic',tr('odTraffic')+': '+fmt(s.scenario.phases[hour].traffic_bps/100)+'%');
}
function updateForm(){
  if(s.dirty||s.pending||formLoad||s.generating)return;
  if(s.day){genChanged();return;}
  if(!s.base)return;
  try{
    s.scenario=configure(s.base,{name:$('scenario-name').value,seed:$('seed').value,requests:$('requests').value,fleet:$('fleet').value},pinnedScenario(s.base));
    $('scenario-json').value=JSON.stringify(s.scenario,null,2);s.formValid=true;
  }catch{s.formValid=false;}
  renderPreview();renderControls();
}
function adopt(scenario,custom){
  if(custom){
    s.base=structuredClone(scenario);s.generation=null;s.day=false;s.nameTouched=true;
    s.custom=true;$('preset').value='custom';
  }
  s.scenario=scenario;s.genDraft=false;formInputs(scenario);render();
}
function applyJSON(){
  if(s.pending||formLoad||s.generating||!s.dirty)return;
  try{
    const raw=$('scenario-json').value;
    const candidate=readSetupJSON(raw);
    if(candidate?.routes?.kind!==s.scenario?.routes?.kind){feedback(tr('selectRoutePreset'),true);return;}
    validateScenario(candidate,s.config?.spatial?.network);
    if(sameScenario(candidate,s.scenario)){restoreJSON();return;}
    $('corridor-enabled').checked=false;
    studio.clearPhase();adopt(candidate,true);feedback(tr('manualNotice'));
  }catch{feedback(tr('checkJson'),true);renderControls();}
}
function restoreJSON(){
  if(!s.scenario||s.pending)return;
  if(s.generation)restoreGeneratorInputs();
  formInputs(s.scenario);render();
}
function resetPreset(){
  if(s.pending||formLoad||s.generating)return;
  s.custom=false;$('preset').value=s.presetKey;
  if(!s.preset){loadPreset();return;}
  $('corridor-enabled').checked=false;studio.clearPhase();
  s.base=structuredClone(s.preset);s.generation=null;s.day=false;s.nameTouched=false;
  adopt(structuredClone(s.preset),false);
}
function renderPreview(){
  const scenario=studio.edited?studio.pending?.scenario:s.formValid&&!s.dirty&&!s.genDraft?s.scenario:null;
  const v=scenario?inspectScenario(scenario):null;
  text('preview-requests',v?fmt(v.requests):'—');text('preview-fleet',v?fmt(v.fleet):'—');
  text('preview-zones',v?fmt(scenario.zones.length):'—');text('preview-duration',v?fmt(v.horizon/3600):'—');
  renderDemand(!studio.edited&&v);studio.preview(v,scenario);
}
let corridorKey='';
function optionList(node,labels,preferred){
  node.replaceChildren();
  labels.forEach((label,i)=>{const o=el('option',label);o.value=String(i);node.append(o);});
  if(labels.length)node.value=String(Math.min(Math.max(0,preferred),labels.length-1));
}
function renderSpatialControls(disabled){
  const n=s.config?.spatial?.network,available=s.config?.spatial?.available&&spatialNetworkValid(n),pinned=pinnedScenario(s.scenario);
  $('spatial-availability').hidden=!s.config?.spatial;
  text('spatial-availability',tr(available?'spatialAvailable':'spatialUnavailable'));
  text('route-mode-badge',tr(pinned?'pinnedMode':'assumed'));
  $('spatial-settings').hidden=!pinned;
  $('corridor-enabled').disabled=disabled||!pinned||s.dirty;
  $('corridor-fields').hidden=!pinned||!$('corridor-enabled').checked;
  $('corridor-fields').disabled=disabled||!pinned||!$('corridor-enabled').checked||s.dirty;
  if(!pinned){corridorKey='';return;}
  text('spatial-source',n.data.source.map_release+' · '+n.data.source.region+' · ODbL-1.0');
  const key=s.scenario.zones.map(z=>z.id).join('|')+'|'+s.scenario.phases.map(p=>p.name+':'+p.duration_seconds).join('|');
  if(key!==corridorKey){
    const names=s.scenario.zones.map(zoneName),phases=s.scenario.phases.map((p,i)=>String(i+1)+' · '+displayLabel(p.name,s.lang));
    optionList($('corridor-from'),names,0);optionList($('corridor-to'),names,2);
    optionList($('corridor-start'),phases,6);optionList($('corridor-end'),phases,9);
    corridorKey=key;
  }
  // Labels can change without resetting the user's selected endpoints or periods.
  for(const id of ['corridor-from','corridor-to'])Array.from($(id).options).forEach((o,i)=>o.textContent=zoneName(s.scenario.zones[i]));
  for(const id of ['corridor-start','corridor-end'])Array.from($(id).options).forEach((o,i)=>o.textContent=String(i+1)+' · '+displayLabel(s.scenario.phases[i].name,s.lang));
}
function renderControls(){
  const disabled=!!s.pending||formLoad||s.generating||!s.token;
  for(const id of ['preset','seed','fleet','requests','scenario-name','scenario-json','apply-json','restore-json','reset'])$(id).disabled=disabled;
  for(const id of ['seed','fleet','requests','scenario-name'])$(id).disabled=disabled||s.dirty;
  $('reset').disabled=disabled;
  const supported=s.config?.twin?.version===1&&twinConfigValid(s.config.twin.defaults);
  $('twin-settings').hidden=!supported;
  $('simulation-mode').disabled=disabled||!supported;
  const detailed=supported&&$('simulation-mode').value==='twin';
  $('twin-fields').hidden=!detailed;$('twin-fields').disabled=disabled||!detailed;
  for(const id of ['gen-region','gen-profile','gen-traffic','generate'])$(id).disabled=disabled||!s.catalog||s.dirty||pinnedScenario(s.scenario);
  $('gen-traffic').required=s.day;
  text('generate',s.generating?tr('genBusy'):tr('generate'));
  const source=s.generation?tr('genReady')+' · '+$('gen-region').selectedOptions[0].textContent:tr('genManual');
  text('gen-status',s.genDraft?tr('genDraft'):source);$('gen-status').dataset.draft=String(s.genDraft);
  renderSpatialControls(disabled);
  const benchmarkSupported=s.config?.benchmark?.available===true&&s.config.benchmark.version===1;
  $('benchmark-settings').hidden=!benchmarkSupported;
  $('bench-enabled').disabled=disabled||!benchmarkSupported;
  const enabled=benchmarkSupported&&$('bench-enabled').checked;
  $('bench-fields').hidden=!enabled;$('bench-fields').disabled=disabled||!enabled;
  let invalid='';
  if(enabled&&s.scenario&&s.formValid){
    try{const plan=currentBenchmark();const a=benchmarkVariants(s.scenario,plan);text('bench-estimate',fmt(a.total)+' · '+tr('benchVisits')+' · '+fmt(a.variants.length*plan.repetitions)+' '+tr('benchN'));}
    catch{invalid=tr('benchInvalid');text('bench-estimate',invalid);}
  }else text('bench-estimate','');
  const econSupported=s.config?.commercial?.version===1&&commercialPlanValid(s.config.commercial.defaults);
  $('commercial-settings').hidden=!econSupported;$('econ-enabled').disabled=disabled||!econSupported;
  const econEnabled=econSupported&&$('econ-enabled').checked;
  $('econ-fields').hidden=!econEnabled;$('econ-fields').disabled=disabled||!econEnabled;
  let econValid=true;if(econEnabled){try{currentCommercial();}catch{econValid=false;}}
  text('econ-error',econValid?'':tr('econInvalid'));
  if(!econValid)invalid=tr('econInvalid');
  if(formLoad)invalid=tr('studioWaiting');
  else if(studio.edited)invalid=tr(studio.pending?'distDraft':'badDist');
  else if(s.dirty)invalid=tr('jsonDirty');
  else if(s.genDraft)invalid=tr(s.generating?'genBusy':'genDraft');
  else if(!s.formValid||!s.scenario)invalid=tr('checkForm');
  else if(!invalid){
    try{buildPlan();}catch(e){invalid=e.message;}
  }
  studio.controls(disabled,invalid);
  $('launch').disabled=s.busy||!s.token||formLoad||s.generating||(!s.pending&&!!invalid);
  text('launch',s.pending?tr('retry'):tr('reviewRun'));
  const current=s.runs.find(r=>r.run_id===s.selected);
  $('cancel').disabled=!active(current)||current?.cancellation_requested||s.busy||!s.token;
  $('open-report').disabled=current?.status!=='completed';
  $('reuse-setup').disabled=disabled||s.dirty||studio.edited||!s.detail||s.detail.run_id!==s.selected||!evidenceReady(s.detail);
  $('refresh').disabled=!s.token||s.polling;
}
function currentBenchmark(){return benchmarkInput({repetitions:$('bench-repetitions').value,demand:$('bench-demand').value,traffic:$('bench-traffic').value},s.scenario,s.config?.benchmark);}
function currentCommercial(){return commercialInput(Object.fromEntries([...commercialRates,"low_cost_bps","high_cost_bps"].map(k=>[k,$("econ-"+k).value])));}
// The same validated plan is used for export, review and the final submission.
function buildPlan(){
  if(!s.scenario||!s.formValid||s.genDraft||s.generating||formLoad||s.dirty||studio.edited)throw new Error(tr('checkForm'));
  const recipe={format:RECIPE_FORMAT,scenario:s.scenario};
  if(s.generation)recipe.generation=s.generation.reference;
  if($('simulation-mode').value==='twin'){
    try{recipe.twin=twinInput({...Object.fromEntries([...twinRates,...twinTimes].map(k=>[k,$('twin-'+k).value])),airport_fifo:$('twin-airport_fifo').checked});}
    catch{throw new Error(tr('twinInvalid'));}
  }
  if(s.scenario.routes.kind==='pinned_graph'){
    try{recipe.spatial=spatialPlanInput(s.config?.spatial?.network,s.scenario,{enabled:$('corridor-enabled').checked,from:$('corridor-from').value,to:$('corridor-to').value,start:$('corridor-start').value,end:$('corridor-end').value,factor:$('corridor-factor').value});}
    catch{throw new Error(tr('spatialInvalid'));}
  }
  if($('bench-enabled').checked&&s.config?.benchmark?.available===true){
    try{recipe.benchmark=currentBenchmark();}catch{throw new Error(tr('benchInvalid'));}
  }
  if($('econ-enabled').checked&&s.config?.commercial?.version===1&&commercialPlanValid(s.config.commercial.defaults)){
    try{recipe.commercial=currentCommercial();}catch{throw new Error(tr('econInvalid'));}
  }
  try{return validateRecipe(recipe,s.config);}catch{throw new Error(tr('checkRun'));}
}
function saveSetup(){
  if(s.pending)return;
  try{
    const plan=buildPlan();
    const blob=new Blob([JSON.stringify(plan)],{type:'application/json'});
    const a=el('a');a.download='spector-studio-'+plan.scenario.seed+'.json';
    a.href=URL.createObjectURL(blob);document.body.append(a);a.click();a.remove();
    setTimeout(()=>URL.revokeObjectURL(a.href),1000);
  }catch(e){onError(e);}
}
function restorePlans({twin,benchmark,commercial,spatial}){
  $('simulation-mode').value=twin?'twin':'coarse';
  const defaults=twin??s.config?.twin?.defaults;
  if(defaults){
    for(const k of twinRates)$('twin-'+k).value=defaults[k]/100;
    for(const k of twinTimes)$('twin-'+k).value=defaults[k];
    $('twin-airport_fifo').checked=defaults.airport_fifo;
  }
  $('bench-enabled').checked=!!benchmark;
  $('bench-repetitions').value=benchmark?.repetitions??3;
  $('bench-demand').value=benchmark?(benchmark.demand_bps??10000)/100:125;
  $('bench-traffic').value=(benchmark?.traffic_bps??10000)/100;
  $('econ-enabled').checked=!!commercial;
  const costs=commercial??s.config?.commercial?.defaults;
  if(costs)for(const k of [...commercialRates,'low_cost_bps','high_cost_bps'])$('econ-'+k).value=(costs[k]/100).toFixed(2);
  const c=spatial?.corridor;
  $('corridor-enabled').checked=!!c;corridorKey='';renderSpatialControls(true);
  if(c){
    $('corridor-from').value=c.from;$('corridor-to').value=c.to;
    $('corridor-start').value=c.start_phase;$('corridor-end').value=c.end_phase-1;
    $('corridor-factor').value=c.extra_bps/100;
  }
}
function openSetup(){
  const file=$('setup-file').files[0];$('setup-file').value='';
  if(file)void importSetup(file);
}
function reuseSetup(){
  const d=s.detail;
  if($('reuse-setup').disabled||!d||d.run_id!==s.selected||!evidenceReady(d)||!confirm(tr('reuseConfirm')))return;
  // Explicit allowlist: no run ID, credentials, timestamps, metrics or report metadata.
  const inputs={format:RECIPE_FORMAT,scenario:d.scenario,generation:d.generation?.reference,
    twin:d.twin,benchmark:d.benchmark,spatial:d.spatial,commercial:d.commercial};
  void importSetup(new Blob([JSON.stringify(inputs)]),d.run_id);
}
async function importSetup(file,sourceId=null){
  if(s.pending||s.generating||s.dirty||studio.edited||formLoad||!s.token)return;
  const epoch=s.epoch;
  formLoad=true;renderControls();
  try{
    if(file.size>MAX_RECIPE_BYTES)throw new Error();
    const raw=new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer());
    if(epoch!==s.epoch)return;
    const plan=parseRecipe(raw,s.config);
    let generation=null;
    if(plan.generation){
      if(!s.catalog)throw new Error();
      const input=plan.generation.input;
      const generated=await request('/scenarios/generate',{method:'POST',body:JSON.stringify(input)});
      if(epoch!==s.epoch)return;
      if(!generatedValid(generated,input,s.config.generator)||!sameScenario(plan.generation,generated.generation.reference)||
        !sameScenario(plan.scenario,generated.scenario)){feedback(tr('badGeneration'),true);return;}
      generation=generated.generation;
    }
    if(sourceId&&(sourceId!==s.selected||s.view!=='report'))return;
    // Only change the live draft after all checks, including regeneration, succeeded.
    studio.reset();s.scenario=plan.scenario;s.base=structuredClone(s.scenario);
    s.generation=generation;s.day=!!generation;s.genDraft=false;s.nameTouched=true;
    s.custom=true;$('preset').value='custom';restoreGeneratorInputs();formInputs(s.scenario);restorePlans(plan);
    if(sourceId)setView('studio');
    feedback(tr('importOK'));
  }catch(e){if(epoch===s.epoch)feedback(e instanceof ApiError?e.message:tr('badImport'),true);}
  finally{if(epoch===s.epoch){formLoad=false;render();}}
}
let reviewed=null;
function reviewRun(event){
  event.preventDefault();
  if(s.busy||!s.token||$('launch').disabled)return;
  if(s.pending){void sendPending();return;}
  try{reviewed=buildPlan();studio.review(reviewed);}
  catch(e){reviewed=null;onError(e);}
}
function confirmRun(){
  if(!reviewed||s.busy||s.pending||!s.token||!$('studio-review').open)return;
  const snapshot=reviewed;
  reviewed=null;$('studio-review').close();
  try{
    if(!sameScenario(snapshot,buildPlan()))throw new Error(tr('reviewChange'));
    const {format,...payload}=snapshot;
    s.pending={...payload,run_id:crypto.randomUUID()};
    void sendPending();
  }catch(e){onError(e);}
}
async function sendPending(){
  if(!s.pending||s.busy||!s.token)return;
  const pending=s.pending,epoch=s.epoch;s.busy=true;renderControls();
  try{
    const run=await request('/runs',{method:'POST',body:JSON.stringify(pending)});
    if(epoch!==s.epoch)return;
    s.pending=null;s.selected=run.run_id;s.detail=null;s.mutation++;
    upsert(run);feedback(tr('accepted'));setView('studio');render();
    schedulePoll(epoch,0);
  }catch(e){
    if(epoch===s.epoch){
      if(e instanceof ApiError&&[400,409,413,422].includes(e.status))s.pending=null;
      onError(e);
      if(s.pending&&e?.status===0)feedback(tr('pending'),true);
    }
  }finally{if(epoch===s.epoch){s.busy=false;renderControls();}}
}
function upsert(run){s.runs=[run,...s.runs.filter(r=>r.run_id!==run.run_id)].sort((a,b)=>b.created_at_ms-a.created_at_ms||a.run_id.localeCompare(b.run_id));}
function schedulePoll(epoch,ms){if(epoch!==s.epoch||!s.token)return;clearTimeout(s.poll);s.poll=setTimeout(()=>poll(epoch),ms);}
async function poll(epoch=s.epoch){
  if(epoch!==s.epoch||!s.token)return;
  if(s.polling){schedulePoll(epoch,500);return;}
  s.polling=true;renderControls();
  try{
    const before=s.mutation;const runs=await request('/runs');if(epoch!==s.epoch||before!==s.mutation)return;
    if(!registryValid(runs,s.config.max_retained))throw new Error(tr('unsupported'));
    registryLoaded=true;s.runs=runs;
    if(s.selected&&!runs.some(r=>r.run_id===s.selected)){s.selected=null;s.detail=null;}
    if(!s.selected&&runs.length)s.selected=runs[0].run_id;
    const current=runs.find(r=>r.run_id===s.selected);
    if(s.detail&&(!sameRun(current,s.detail)||s.detail.status!==current.status))s.detail=null;
    if(current?.status==='completed'&&!s.detail)await loadDetail(current.run_id);
    if(epoch!==s.epoch||before!==s.mutation)return;status('connected');monitor.observe(runs);render();
  }catch(e){if(epoch===s.epoch){status('degraded');renderOverview();player.render();experiments.render();monitor.render();center.render();onError(e);}}
  finally{
    if(epoch===s.epoch){s.polling=false;renderControls();schedulePoll(epoch,s.runs.some(active)?1000:5000);}
  }
}
async function loadDetail(id){
  const epoch=s.epoch,seq=++s.detailSeq,mutation=s.mutation;
  try{
    const d=await request('/runs/'+encodeURIComponent(id));
    if(epoch!==s.epoch||seq!==s.detailSeq||s.selected!==id||mutation!==s.mutation)return;
    const row=s.runs.find(r=>r.run_id===id);
    if(!sameRun(row,d)||!registryValid([d],1)||(row.status==='completed'&&d.status!=='completed'))throw new Error(tr('reportMismatch'));
    detailFailure=null;s.detail=d;overviewKey='';upsert(d);render();
  }catch(e){if(epoch===s.epoch&&seq===s.detailSeq&&s.selected===id){detailFailure=id;renderOverview();player.render();experiments.render();monitor.render();center.render();onError(e);}}
}
async function select(id){
  s.selected=id;s.detail=null;detailFailure=null;const run=s.runs.find(r=>r.run_id===id);
  setView(run?.status==='completed'?'report':'studio');render();await loadDetail(id);
}
async function cancel(){
  const id=s.selected,epoch=s.epoch;if(!id||s.busy||!confirm(tr('confirmCancel')))return;
  s.busy=true;renderControls();
  try{const run=await request('/runs/'+encodeURIComponent(id)+'/cancel',{method:'POST'});if(epoch!==s.epoch)return;s.mutation++;upsert(run);if(s.detail?.run_id===id)s.detail=null;feedback(tr('cancelSent'));render();schedulePoll(epoch,0);}
  catch(e){onError(e);}finally{if(epoch===s.epoch){s.busy=false;renderControls();}}
}
async function remove(id){
  if(!confirm(tr('removeConfirm')))return;const epoch=s.epoch;
  try{await request('/runs/'+encodeURIComponent(id),{method:'DELETE'});if(epoch!==s.epoch)return;s.mutation++;s.runs=s.runs.filter(r=>r.run_id!==id);if(s.selected===id){s.selected=null;s.detail=null;}feedback(tr('removed'));render();schedulePoll(epoch,0);}
  catch(e){onError(e);}
}
function renderCurrent(){
  const run=s.runs.find(r=>r.run_id===s.selected);const p=progress(run);
  $('studio-current').hidden=!run;
  text('current-id',run?run.run_id:tr('noSelected'));const badge=$('current-state');
  text('current-state',run?tr(run.cancellation_requested&&active(run)?'cancelling':run.status):'—');badge.dataset.status=run?.status||'';
  $('progress').max=p.max;$('progress').value=p.value;
  const error=run?.error_code?' · '+run.error_code:'';
  text('progress-label',run?fmt(p.value)+' / '+fmt(p.max)+' '+tr(run.benchmark?'benchVisits':'processed')+error:'—');
}
function renderRuns(){
  text('nav-count',s.runs.length);text('history-limit',fmt(s.runs.length)+' / '+fmt(s.config?.max_retained)+' '+tr('recordCount'));
  $('history-empty').hidden=s.runs.length>0;const tbody=$('runs');
  // Preserve focused row actions during periodic refresh.
  const focused=document.activeElement?.dataset?.runAction;const focusedId=document.activeElement?.dataset?.runId;
  tbody.replaceChildren();
  for(const r of s.runs){
    const row=el('tr');const cell=el('td',r.scenario_name);if(r.spatial)cell.append(el('div',tr('pinnedMode'),'muted small'));row.append(cell);
    const state=el('td'),badge=el('span',tr(r.cancellation_requested&&active(r)?'cancelling':r.status),'badge');badge.dataset.status=r.status;state.append(badge);
    const countCell=el('td',fmt(r.total_requests));if(r.benchmark)countCell.append(el('small',tr('benchVisits'),'muted small'));row.append(state,countCell,el('td',date(r.created_at_ms)));
    const buttons=el('td');const inspectButton=el('button',tr('view'),'quiet');inspectButton.type='button';inspectButton.dataset.runId=r.run_id;inspectButton.dataset.runAction='view';inspectButton.addEventListener('click',()=>select(r.run_id));buttons.append(inspectButton);
    if(!active(r)){const d=el('button',tr('remove'),'quiet');d.type='button';d.dataset.runId=r.run_id;d.dataset.runAction='remove';d.addEventListener('click',()=>remove(r.run_id));buttons.append(d);}
    row.append(buttons);tbody.append(row);
  }
  if(focused&&focusedId){for(const e of tbody.querySelectorAll('button'))if(e.dataset.runAction===focused&&e.dataset.runId===focusedId){e.focus({preventScroll:true});break;}}
}
function reportRows(r){
  const a=r.baseline.metrics,b=r.spector.metrics;
  return [
    ['assigned',a.counts.assigned,b.counts.assigned,r.delta.assigned],
    ['completedTrips',a.counts.completed_by_horizon,b.counts.completed_by_horizon,r.delta.completed_by_horizon],
    ['assignmentRate',a.assignment_rate_bps/100,b.assignment_rate_bps/100,r.delta.assignment_rate_bps/100],
    ['pickup',a.p95_pickup_seconds,b.p95_pickup_seconds,r.delta.p95_pickup_seconds],
    ['emptyKm',a.deadhead_meters/1000,b.deadhead_meters/1000,r.delta.deadhead_meters/1000],
    ['utilization',a.utilization_bps/100,b.utilization_bps/100,(b.utilization_bps-a.utilization_bps)/100],
    ['gross',a.projected_money.gross_halalas/100,b.projected_money.gross_halalas/100,r.delta.gross_halalas/100],
    ['contribution',a.projected_money.supplier_contribution_halalas/100,b.projected_money.supplier_contribution_halalas/100,r.delta.supplier_contribution_halalas/100]
  ];
}
function twinRows(r){
  const a=r.baseline,b=r.spector,total=r.total_requests,h=r.horizon_seconds*r.fleet_size;
  const count=(p,k)=>p.app[k]+p.street[k];
  const avg=p=>p.airport_offers?p.airport_queue_wait_seconds_sum/p.airport_offers:null;
  return [
    ['completedTrips',count(a,'completed'),count(b,'completed')],
    ['twinCompletion',100*count(a,'completed')/total,100*count(b,'completed')/total],
    ['twinP50',a.p50_pickup_seconds,b.p50_pickup_seconds],
    ['twinP95',a.p95_pickup_seconds,b.p95_pickup_seconds],
    ['twinOccupied',100*a.fleet_state_seconds[3]/h,100*b.fleet_state_seconds[3]/h],
    ['twinAirportOffers',a.airport_offers,b.airport_offers],
    ['twinAirportWait',avg(a),avg(b)]
  ].map(([k,x,y])=>[k,x,y,x===null||y===null?null:y-x]);
}
const twinStateLabel=k=>tr(k==='pickup'?'state_pickup':k);
function tableHead(id,labels){const head=$(id);head.replaceChildren();const row=el('tr');for(const label of labels){const cell=el('th',label);cell.scope='col';row.append(cell);}head.append(row);}
function tableRow(target,values){const row=el('tr');for(const value of values)row.append(el('td',value));target.append(row);}
function renderTwin(r,d){
  tableHead('channel-head',[tr('metric'),tr('baseline')+' / '+tr('appChannel'),'Spector / '+tr('appChannel'),tr('baseline')+' / '+tr('streetChannel'),'Spector / '+tr('streetChannel')]);
  const body=$('channel-body');body.replaceChildren();
  for(const k of twinCountKeys){const label=k==='accepted'||k==='completed'?'count_'+k:k;tableRow(body,[tr(label),...['app','street'].flatMap(c=>[fmt(r.baseline[c][k]),fmt(r.spector[c][k])])]);}
  const policy=$('twin-policy').value==='baseline'?'baseline':'spector',p=r[policy];
  const states=$('twin-state-summary');states.replaceChildren();
  for(const [i,k] of twinStates.entries()){const pct=100*p.fleet_state_seconds[i]/(r.fleet_size*r.horizon_seconds),card=el('div');
    const bar=el('progress');bar.max=100;bar.value=pct;bar.setAttribute('aria-label',twinStateLabel(k));
    card.append(el('span',twinStateLabel(k),'muted small'),el('strong',fmt(pct)+'%'),bar);states.append(card);}
  const keys=[...twinStates,'airport_idle'];tableHead('timeline-head',[tr('virtualSecond'),...keys.map(twinStateLabel)]);
  const timeline=$('timeline-body');timeline.replaceChildren();for(const q of p.snapshots)tableRow(timeline,[fmt(q.second),...keys.map(k=>fmt(q.fleet[k]))]);
  tableHead('trace-head',['virtualSecond','vehicleID','requestID','zone','transition','reason'].map(tr));
  const trace=$('trace-body');trace.replaceChildren();for(const e of p.trace.slice(0,30))tableRow(trace,[fmt(e.second),fmt(e.vehicle_id),fmt(e.request_id),zoneName(d.scenario.zones[e.zone]),twinStateLabel(e.from)+' → '+twinStateLabel(e.to),tr(e.reason)]);
  text('trace-caption',tr('traceExplain')+': '+fmt(p.event_count)+' · SHA-256: '+p.event_sha256);
}
function change(v){return Number.isFinite(v)?(v>0?'+':'')+fmt(v):'—';}
let spatialReportKey='';
function renderSpatialReport(r,d){
  const e=r.route_evidence,n=e.network.data,scenario=d.scenario,p=e.plan,c=p.corridor;
  const key=d.run_id+'|'+e.plan_sha256;
  if(key!==spatialReportKey){
    optionList($('spatial-phase'),scenario.phases.map((p,i)=>String(i+1)+' · '+displayLabel(p.name,s.lang)),c?.start_phase??0);
    spatialReportKey=key;
  }
  Array.from($('spatial-phase').options).forEach((o,i)=>o.textContent=String(i+1)+' · '+displayLabel(scenario.phases[i].name,s.lang));
  const phase=e.phase_traffic[Number($('spatial-phase').value)]||e.phase_traffic[0],kind=$('spatial-matrix').value==='passenger'?'passenger':'pickup';
  const matrix=n[kind],seconds=phase[kind+'_seconds'],names=scenario.zones.map(z=>z.id);
  text('spatial-reachable',fmt(matrix.flat().filter(x=>x.status==='reachable').length)+' / '+fmt(names.length**2));
  text('spatial-eligible',fmt(phase.eligible_pickup_cells)+' / '+fmt(names.length**2));
  text('spatial-traffic',fmt(phase.traffic_bps/100)+'%');
  text('spatial-effective',phase.effective_corridor_bps==null?'—':fmt(phase.effective_corridor_bps/100)+'%');
  text('spatial-corridor-info',c?names[c.from]+' → '+names[c.to]+' · '+tr(phase.effective_corridor_bps==null?'corridorInactive':'corridorActive'):tr('corridorOff'));
  tableHead('spatial-head',['↘',...names]);const body=$('spatial-body');body.replaceChildren();
  matrix.forEach((row,i)=>{
    const trr=el('tr'),th=el('th',names[i]);th.scope='row';trr.append(th);
    row.forEach((cell,j)=>{
      const td=el('td'),elapsed=seconds[i][j];
      td.dataset.corridor=String(!!c&&c.from===i&&c.to===j&&phase.effective_corridor_bps!==null);
      if(elapsed===null){td.dataset.state='unreachable';td.textContent=tr(cell.status);}
      else{
        td.dataset.state=kind==='pickup'&&elapsed>scenario.max_pickup_seconds?'outside':'reachable';
        td.append(el('strong',fmt(elapsed/60)+' min'),el('small',fmt(cell.leg.meters/1000)+' km · '+tr('baselineTime')+' '+fmt(cell.leg.seconds/60)+' min'));
        if(td.dataset.state==='outside')td.append(el('small',tr('notEligible')));
        td.title=tr('snapOffsets')+': '+fmt(cell.origin_snap_cm/100)+' / '+fmt(cell.destination_snap_cm/100)+' · '+tr('speedAssumed')+': '+fmt(cell.segments_without_posted_speed)+' / '+fmt(cell.segments);
      }
      trr.append(td);
    });body.append(trr);
  });
}
function renderReport(){
  center.render();
  const d=s.detail,r=d?.report,valid=evidenceReady(d);
  $('report-experiment').hidden=$('cc-experiment').hidden=!valid||r.report_kind!=='paired_benchmark';
  $('report-twin').hidden=$('cc-twin').hidden=!valid||r.report_kind!=='hybrid_twin';
  $('report-body').hidden=!valid;$('report-empty').hidden=valid;$('export').disabled=!valid;
  text('report-caption',valid?d.scenario_name:d?.status==='completed'?tr('reportMismatch'):tr('reportDesc'));
  const benchmark=valid&&r.report_kind==='paired_benchmark';
  if(!benchmark)benchRenderedKey='';
  $('benchmark-results').hidden=!benchmark;$('single-comparison').hidden=benchmark;$('metrics').hidden=benchmark;
  const twin=valid&&!benchmark&&r.report_kind==='hybrid_twin';
  const spatial=valid&&!benchmark&&r.route_evidence.kind==='pinned_regional';
  $('twin-results').hidden=!twin;$('spatial-results').hidden=!spatial;
  text('report-disclaimer',tr(spatial?'spatialDisclaimer':twin?'twinDisclaimer':'disclaimer'));
  $('commercial-results').hidden=!valid||d.commercial==null;
  $('econ-legacy-note').hidden=!valid||d.commercial==null||twin||benchmark;
  if(!valid||d.commercial==null)econRenderedKey='';
  if(!valid)return;
  if(d.commercial!=null)renderCommercial(r,d);
  if(benchmark){text('report-disclaimer',tr('benchDisclaimer'));renderBenchmark(r,d);return;}
  if(twin)renderTwin(r,d);
  if(spatial)renderSpatialReport(r,d);
  const rows=twin?twinRows(r):reportRows(r);const metrics=$('metrics'),table=$('comparison');metrics.replaceChildren();table.replaceChildren();
  for(const [key,a,b,delta] of rows){
    if(['assigned','pickup','emptyKm','assignmentRate','utilization','contribution','completedTrips','twinCompletion','twinP95','twinOccupied','twinAirportOffers'].includes(key)){
      const card=el('div',undefined,'metric-card');card.append(el('span',tr(key),'muted'),el('strong',fmt(b)),el('span',tr('delta')+': '+change(delta),'change'));metrics.append(card);
    }
    const row=el('tr');row.append(el('td',tr(key)),el('td',fmt(a)),el('td',fmt(b)),el('td',change(delta)));table.append(row);
  }
  const p=$('provenance');p.replaceChildren();
  const generated=d.generation;
  const proof=[['sourceClass',spatial?tr('spatialSource'):generated?tr('genReady'):tr('genManual')]];
  if(spatial){const e=r.route_evidence,n=e.network.data;proof.push(['mapRelease',n.source.map_release],['mapHash',n.graph_sha256],['networkHash',e.network.network_sha256],['spatialHash',e.plan_sha256],['mapLicense',n.source.license+' · '+n.source.attribution]);}
  if(twin)proof.push(['mode',tr('twinMode')],['twinHash',r.twin_sha256],['odHash',r.od_workload_sha256],['baselineTrace',r.baseline.event_sha256],['spectorTrace',r.spector.event_sha256]);
  if(generated)proof.push(['generatorVersion',generated.reference.generator_version],['catalogHash',generated.reference.catalog_sha256],['dataset',generated.dataset_id],['region',generated.reference.input.region],['profile',generated.reference.input.profile],['modelLicense',generated.license],['modelAssumptions',generated.assumptions.map(v=>displayLabel(v,s.lang)).join(' • ')]);
  for(const [k,v] of [...proof,['runId',d.run_id],['dataMode',tr('synthetic')+' · '+tr(spatial?'pinnedMode':'assumed')],['engine',r.engine_version],['submitted',d.submitted_build],['build',d.execution_build],['seed',fmt(r.seed)],['timeZone',r.time_zone],['scenarioHash',r.scenario_sha256],['workloadHash',r.workload_sha256]]){
    p.append(el('dt',tr(k)),el('dd',v??'—'));
  }
}
function exportReport(){
  if(!evidenceReady(s.detail))return;
  const blob=new Blob([JSON.stringify({lab_schema_version:s.detail?.commercial!=null||s.config?.commercial?.version===1?6:s.detail?.benchmark!=null?5:s.config?.spatial?.version===1?4:s.config?.twin?.version===1?3:2,...s.detail},null,2)],{type:'application/json'});
  const url=URL.createObjectURL(blob),a=document.createElement('a');a.href=url;a.download='spector-lab-'+s.detail.run_id+'.json';document.body.append(a);a.click();a.remove();setTimeout(()=>URL.revokeObjectURL(url),1000);
}
function render(){
  renderPreview();renderCurrent();renderControls();renderRuns();renderReport();renderOverview();player.render();experiments.render();monitor.render();
  text('build-label',s.config?.build||'');
}
$('connect-form').addEventListener('submit',connect);
$('scenario-form').addEventListener('submit',reviewRun);
$('confirm-run').addEventListener('click',confirmRun);
$('studio-review').addEventListener('close',()=>{reviewed=null;});
$('save-setup').addEventListener('click',saveSetup);
$('reuse-setup').addEventListener('click',reuseSetup);
$('open-setup').addEventListener('click',()=>$('setup-file').click());
$('setup-file').addEventListener('change',openSetup);
for(const id of ['twin-fields','corridor-fields'])$(id).addEventListener('input',renderControls);
$('simulation-mode').addEventListener('change',renderControls);
for(const id of ['econ-enabled',...commercialRates.map(k=>'econ-'+k),'econ-low_cost_bps','econ-high_cost_bps'])$(id).addEventListener('input',renderControls);
for(const id of ['econ-arm','econ-seed'])$(id).addEventListener('change',()=>{if(evidenceReady(s.detail)&&s.detail.commercial)renderCommercial(s.detail.report,s.detail);});
for(const id of ['bench-enabled','bench-repetitions','bench-demand','bench-traffic'])$(id).addEventListener('input',renderControls);
for(const id of ['bench-arm','bench-pair-metric'])$(id).addEventListener('change',()=>{if(s.detail?.report?.report_kind==='paired_benchmark'&&evidenceReady(s.detail))renderBenchmark(s.detail.report,s.detail);});
$('corridor-enabled').addEventListener('change',renderControls);
$('spatial-phase').addEventListener('change',renderReport);
$('spatial-matrix').addEventListener('change',renderReport);
$('twin-policy').addEventListener('change',renderReport);
$('lock').addEventListener('click',()=>disconnect());
$('language').addEventListener('change',()=>{const lang=$('language').value;if(!validLanguage(lang)||lang===s.lang)return;s.lang=lang;rememberLanguage(lang);$('feedback').hidden=true;translate();});
$('generate').addEventListener('click',generateScenario);
$('gen-region').addEventListener('change',()=>{renderGeneratorOptions();genChanged();});
$('gen-profile').addEventListener('change',genChanged);
$('gen-traffic').addEventListener('input',genChanged);
$('od-hour').addEventListener('change',renderOD);
$('preset').addEventListener('change',loadPreset);
for(const id of ['scenario-name','fleet','requests','seed'])$(id).addEventListener('input',()=>{if(id==='scenario-name')s.nameTouched=true;updateForm();});
$('scenario-json').addEventListener('input',()=>{s.dirty=true;renderPreview();renderControls();});
$('apply-json').addEventListener('click',applyJSON);
$('restore-json').addEventListener('click',restoreJSON);
$('reset').addEventListener('click',resetPreset);
$('refresh').addEventListener('click',()=>schedulePoll(s.epoch,0));
$('cancel').addEventListener('click',cancel);
$('open-report').addEventListener('click',()=>{if(s.selected)select(s.selected);});
$('export').addEventListener('click',exportReport);
$('dismiss').addEventListener('click',()=>{$('feedback').hidden=true;});
document.querySelectorAll('[data-view]').forEach(b=>b.addEventListener('click',()=>setView(b.dataset.view)));

// Server computes all comparisons and intervals. The UI formats signed values,
// keeps every seed visible and verifies the report contract before rendering.
const armLabel=a=>tr({base:'benchBase',demand:'benchDemandArm',traffic:'benchTrafficArm'}[a]);
const metricLabel=m=>tr(({offered_or_assigned:'benchOffered',completed:'benchCompleted',completed_bps:'benchCompletionRate',no_supply:'benchNoSupply',p95_pickup_seconds:'benchPickup',busy_bps:'benchBusy'})[m]);
const scaleMetric=(m,n)=>n===null?null:n/(['completed_bps','busy_bps'].includes(m)?100:1);
const statValue=(m,n)=>n===null?null:scaleMetric(m,n/1000);
const benchFmt=n=>Number.isFinite(n)?new Intl.NumberFormat(numberLocale(s.lang),{maximumFractionDigits:5}).format(n):'—';
const benchChange=n=>Number.isFinite(n)?(n>0?'+':'')+benchFmt(n):'—';
function benchTable(head,body,labels,rows){
  const h=el('tr');for(const label of labels){const th=el('th',label);th.scope='col';h.append(th);}$(head).replaceChildren(h);
  $(body).replaceChildren(...rows.map(values=>{
    const row=el('tr');for(const [i,v] of values.entries()){const cell=el(i===0?'th':'td');if(i===0)cell.scope='row';if(v instanceof Node)cell.append(v);else cell.textContent=v??'—';row.append(cell);}return row;
  }));
}
function renderBenchmark(r,d){
  const selected=r.variants.some(v=>v.arm===$('bench-arm').value)?$('bench-arm').value:'base';
  const chosenMetric=benchmarkMetrics.includes($('bench-pair-metric').value)?$('bench-pair-metric').value:'completed';
  const key=[d.run_id,r.experiment_sha256,s.lang,selected,chosenMetric].join('|');
  if(benchRenderedKey===key)return;
  benchRenderedKey=key;
  const options=r.variants.map(v=>{const o=el('option',armLabel(v.arm));o.value=v.arm;return o;});
  $('bench-arm').replaceChildren(...options);$('bench-arm').value=r.variants.some(v=>v.arm===selected)?selected:'base';
  const v=r.variants.find(v=>v.arm===$('bench-arm').value)||r.variants[0];
  const statsOf=(x,m)=>x.stats.find(q=>q.metric===m);
  const delta=(x,m)=>benchChange(statValue(m,statsOf(x,m).mean_delta_milli));
  $('bench-metrics').replaceChildren(...[[tr('benchVisits'),fmt(r.total_requests),tr('benchMode')],[tr('benchN'),fmt(r.plan.repetitions*r.variants.length),tr('benchArm')+': '+fmt(r.variants.length)],[tr('benchCompleted')+' Δ · '+armLabel(v.arm),delta(v,'completed'),tr('benchMean')],[tr('benchPickup')+' Δ · '+armLabel(v.arm),delta(v,'p95_pickup_seconds'),tr('benchMean')]].map(([k,value,sub])=>{const c=el('article',undefined,'metric-card');c.append(el('span',k,'muted'),el('strong',value),el('span',sub,'muted small'));return c;}));
  benchTable('bench-arm-head','bench-arm-body',[tr('benchArm'),tr('benchRequests'),tr('benchCompleted')+' Δ',tr('benchPickup')+' Δ',tr('benchCompletionRate')+' Δ'],
    r.variants.map(x=>[armLabel(x.arm),fmt(x.requests_per_seed),delta(x,'completed'),delta(x,'p95_pickup_seconds'),delta(x,'completed_bps')]));
  const route=v.route_evidence;
  text('bench-arm-info',fmt(v.pairs.length)+' · '+tr('benchN')+' · '+fmt(v.requests_per_seed)+' · '+tr('benchRequests')+' · '+tr(route.kind==='pinned_regional'?'pinnedMode':'assumed')+(route.kind==='pinned_regional'?' · '+route.network.data.source.map_release:''));
  benchTable('bench-stats-head','bench-stats-body',[tr('metric'),tr('baseline'), 'Spector',tr('benchMean'),tr('benchSd'),tr('benchCi'),tr('benchN'),tr('benchSigns')],
    v.stats.map(q=>{
      const m=q.metric, val=n=>benchFmt(statValue(m,n)),ci=q.ci95_low_milli===null?'—':('['+val(q.ci95_low_milli)+', '+val(q.ci95_high_milli)+']');
      const signs=fmt(q.improved)+' / '+fmt(q.tied)+' / '+fmt(q.worsened)+(m==='busy_bps'?' · '+tr('benchNeutral'):'');
      return [metricLabel(m),val(q.baseline_mean_milli),val(q.spector_mean_milli),benchChange(statValue(m,q.mean_delta_milli)),val(q.sample_sd_milli),ci,fmt(q.n),signs];
    }));
  const oldMetric=chosenMetric;
  $('bench-pair-metric').replaceChildren(...benchmarkMetrics.map(m=>{const o=el('option',metricLabel(m));o.value=m;return o;}));
  $('bench-pair-metric').value=benchmarkMetrics.includes(oldMetric)?oldMetric:'completed';
  const metric=$('bench-pair-metric').value;
  benchTable('bench-pair-head','bench-pair-body',[tr('seed'),metricLabel(metric)+' · '+tr('baseline'),metricLabel(metric)+' · Spector',tr('delta'),tr('benchWorkload')],
    v.pairs.map(p=>{
      const proof=el('details');proof.append(el('summary',p.workload_sha256.slice(0,12)+'…'));for(const [k,x] of [['scenarioHash',p.scenario_sha256],['workloadHash',p.workload_sha256],['odHash',p.od_workload_sha256],['benchWorkload',p.report_sha256]]){const line=el('p',tr(k)+': '+x,'muted small');line.dir='ltr';proof.append(line);}
      const a=scaleMetric(metric,p.baseline[metric]),b=scaleMetric(metric,p.spector[metric]);
      return [fmt(p.seed),benchFmt(a),benchFmt(b),benchChange(a===null||b===null?null:b-a),proof];
    }));
  const names={cardinality:'benchObjectiveCard',total_eta:'benchObjectiveEta',oldest_tie:'benchObjectiveOld',eta_before_age:'benchObjectiveEtaAge',unreachable:'benchObjectiveNo'};
  $('bench-parity-cases').replaceChildren(...r.parity.map(c=>{
    const card=el('article',undefined,'bench-case');card.append(el('h3',tr(names[c.name])));
    const matrix=el('div',c.costs.map(row=>'['+row.map(x=>x??'—').join(', ')+']').join(' / '),'bench-matrix');matrix.dir='ltr';card.append(el('span',tr('benchCost'),'muted small'),matrix);
    for(const [label,assign,matches,seconds] of [[tr('baseline'),c.greedy,c.greedy_matches,c.greedy_pickup_seconds],['Spector / Core',c.optimized,c.core_matches,c.core_pickup_seconds]]){
      const row=el('div',undefined,'bench-case-result');row.append(el('span',label),el('strong',fmt(matches)+' · '+fmt(seconds)+'s'));card.append(row);
      const ids=el('small',assign.map((x,i)=>'R'+(i+1)+' → '+(x===null?'—':'V'+(x+1))).join('  ·  '),'muted');ids.dir='ltr';card.append(ids);
    }
    return card;
  }));
  const proof=$('provenance');proof.replaceChildren();
  const rows=[['runId',d.run_id],['benchModeProof',tr(r.mode==='hybrid_twin'?'twinMode':'coarse')],['dataMode',tr('synthetic')],['engine',r.engine_version],['benchContract',r.core_contract+' · '+r.queue_policy],['benchReference',r.baseline_version],['benchOperator',tr('benchOperatorMissing')],['submitted',d.submitted_build],['build',d.execution_build],['benchRoot',r.scenario_sha256],['benchExperiment',r.experiment_sha256],['seed',fmt(r.seed)],['timeZone',r.time_zone]];
  if(r.twin_sha256)rows.push(['twinHash',r.twin_sha256]);
  if(d.generation)rows.push(['generatorVersion',d.generation.reference.generator_version],['catalogHash',d.generation.reference.catalog_sha256],['dataset',d.generation.dataset_id]);
  if(route.kind==='pinned_regional')rows.push(['mapRelease',route.network.data.source.map_release],['mapHash',route.network.data.graph_sha256],['networkHash',route.network.network_sha256],['spatialHash',route.plan_sha256],['mapLicense',route.network.data.source.license+' · '+route.network.data.source.attribution]);
  for(const [k,value] of rows)proof.append(el('dt',tr(k)),el('dd',value??'—'));
}

function renderCommercial(r,d){
  const multi=r.report_kind==='paired_benchmark',snap=multi?r.commercial:r.commercial.snapshot;
  const arm=multi?(r.variants.find(x=>x.arm===$('econ-arm').value)||r.variants[0]):null;
  const selected=multi?(arm.pairs.find(x=>String(x.seed)===$('econ-seed').value)||arm.pairs[0]):null;
  const key=[d.run_id,s.lang,arm?.arm,selected?.seed,snap.plan_sha256].join('|');
  if(econRenderedKey===key)return;econRenderedKey=key;
  const pair=multi?selected.commercial:r.commercial.pair;
  $('econ-benchmark-select').hidden=!multi;$('econ-range').hidden=!multi;
  if(multi){
    $('econ-arm').replaceChildren(...r.variants.map(v=>{const o=el('option',armLabel(v.arm));o.value=v.arm;return o;}));$('econ-arm').value=arm.arm;
    $('econ-seed').replaceChildren(...arm.pairs.map(v=>{const o=el('option',fmt(v.seed));o.value=String(v.seed);return o;}));$('econ-seed').value=String(selected.seed);
  }
  const sar=n=>n===null?'—':fmt(n/100),km=n=>fmt(n/1000),pct=n=>n===null?'—':fmt(n/100);
  const delta=(a,b)=>a===null||b===null?null:b-a;
  const change=(format,a,b)=>{const x=delta(a,b);return x===null?'—':(x>0?'+':'')+format(x);};
  const a=pair.baseline,b=pair.spector;
  const metrics=[['econCombined',b.cases[1].combined_contribution_halalas,a.cases[1].combined_contribution_halalas,sar],
    ['econGross',b.ledger.revenue.gross_halalas,a.ledger.revenue.gross_halalas,sar],
    ['econEmpty',b.ledger.empty_meters,a.ledger.empty_meters,km],
    ['econUse',b.utilization_bps,a.utilization_bps,pct]];
  $('econ-metrics').replaceChildren(...metrics.map(([k,x,y,f])=>{
    const card=el('article',undefined,'metric-card');card.append(el('span',tr(k),'muted'),el('strong',f(x)),el('small',tr('delta')+': '+change(f,y,x),'muted'));return card;
  }));
  const rows=[
    ['econCompleted',v=>v.ledger.completed,fmt],['econEmpty',v=>v.ledger.empty_meters,km],['econOccupied',v=>v.ledger.occupied_meters,km],
    ['econEmptyShare',v=>v.empty_share_bps,pct],['econUse',v=>v.utilization_bps,pct],['econOccupiedShare',v=>v.occupied_share_bps,pct],
    ['econGrossPerTrip',v=>v.gross_per_completed_halalas,sar],
    ...[['econGross','gross_halalas'],['econNet','net_halalas'],['econVat','vat_halalas'],['econSupplier','supplier_halalas'],['econPlatform','platform_halalas']].map(([k,x])=>[k,v=>v.ledger.revenue[x],sar]),
    ...[['econDistance','distance_halalas'],['econBusy','busy_halalas'],['econFleet','fleet_halalas'],['econPlatformCost','platform_cost_halalas'],['econSupplierContrib','supplier_contribution_halalas'],['econPlatformContrib','platform_contribution_halalas'],['econCombined','combined_contribution_halalas']].map(([k,x])=>[k,v=>v.cases[1][x],sar])];
  benchTable('econ-ledger-head','econ-ledger-body',[tr('metric'),tr('baseline'),'Spector',tr('delta')],rows.map(([k,f,format])=>[tr(k),format(f(a)),format(f(b)),change(format,f(a),f(b))]));
  benchTable('econ-case-head','econ-case-body',[tr('econCase'),tr('baseline')+' · '+tr('econCombined'),'Spector · '+tr('econCombined'),tr('delta')],
    ['econLow','econBase','econHigh'].map((k,i)=>[tr(k)+' · '+fmt(b.cases[i].cost_bps/100)+'%',sar(a.cases[i].combined_contribution_halalas),sar(b.cases[i].combined_contribution_halalas),change(sar,a.cases[i].combined_contribution_halalas,b.cases[i].combined_contribution_halalas)]));
  if(multi){
    const rows=arm.pairs.map(p=>{const aa=p.commercial.baseline.cases[1].combined_contribution_halalas,bb=p.commercial.spector.cases[1].combined_contribution_halalas;return [fmt(p.seed),sar(aa),sar(bb),change(sar,aa,bb)];});
    const diffs=arm.pairs.map(p=>p.commercial.spector.cases[1].combined_contribution_halalas-p.commercial.baseline.cases[1].combined_contribution_halalas);
    rows.push([tr('econRanges'),'—','—',sar(Math.min(...diffs))+' / '+sar(Math.max(...diffs))]);
    rows.push([tr('econMean'),'—','—',sar(diffs.reduce((a,b)=>a+b,0)/diffs.length)]);
    benchTable('econ-range-head','econ-range-body',[tr('seed'),tr('baseline'),'Spector',tr('delta')],rows);
  }
  const ev=$('econ-evidence');ev.replaceChildren();
  const entries=[['econTariff',snap.tariff.code+' · v'+snap.tariff.version+' · '+snap.tariff.source],['econTariffHash',snap.tariff_sha256],['econPlanHash',snap.plan_sha256],...commercialRates.map(k=>[k,sar(snap.plan[k])]),['low_cost_bps',pct(snap.plan.low_cost_bps)],['high_cost_bps',pct(snap.plan.high_cost_bps)],['econFormula',tr('econFormulaText')]];
  for(const [k,x] of entries)ev.append(el('dt',tr(k)),el('dd',x));
  const tariff=el('pre',JSON.stringify(snap.tariff,null,2),'econ-tariff');tariff.dir='ltr';const dd=el('dd');dd.append(tariff);ev.append(el('dt',tr('econTariff')),dd);
}

// UI-01: render a single retained experiment. Never infer measurements from a draft.
const appearance = matchMedia('(prefers-color-scheme: dark)');
let manualTheme = false, mapPreference = true, lastSelection = null;
let registryLoaded = false, detailFailure = null, overviewKey = '';
const mapImage = new Image();
const unitKeys = {wait:'secondsShort',emptyDistance:'kmShort',rate:'percentShort'};
const metricGlyphs = {trips:'\uf3ff',wait:'\uf4be',cancelledCount:'\uf404',emptyDistance:'\uf36f',unserved:'\uf660',rate:'\uf5c5'};
function icon(code) {
  const i=el('i',code,'ci'); i.setAttribute('aria-hidden','true'); return i;
}
function applyAppearance(dark) {
  document.documentElement.dataset.theme=dark?'dark':'light';
  $('theme').setAttribute('aria-pressed',String(dark));
  $('theme').firstElementChild.textContent=dark?'\uf4b6':'\uf716';
  mapImage.src=dark?'/assets/riyadh-dark.webp':'/assets/riyadh-light.webp';
}
function localizeShell() {
  $('language').setAttribute('aria-label',tr('languageLabel'));
  for(const [id,key] of [['refresh','refresh'],['close-metric','dismissMessage'],['theme','darkTheme'],['lock','lock'],['dismiss','dismissMessage'],['navigation','workspace'],['cc-progress','processed'],['progress','processed'],['twin-policy','comparison']]) {
    $(id).setAttribute('aria-label',tr(key));
    if(id==='theme'||id==='lock') $(id).title=tr(key);
  }
}
function refreshSelection(id) {
  if (!s.runs.some(r=>r.run_id===id)) return;
  s.selected=id; s.detail=null; detailFailure=null;
  if(s.view!=='overview'||document.activeElement!==$('cc-run'))setView('overview');
  render();
  if(s.runs.find(r=>r.run_id===id)?.status==='completed') void loadDetail(id);
}
function zoneName(zone) {
  return displayZone(zone.name,s.lang);
}
function drawAllocation() {
  if ($('cc-map').hidden || $('overview-view').hidden || $('cc-ready').hidden || !s.detail || !mapImage.naturalWidth) return;
  drawZoneMap($('cc-canvas'),s.detail.scenario.zones,listInstead);
}
function drawZoneMap(canvas,zones,fallback) {
  const width=canvas.clientWidth, height=canvas.clientHeight;
  if (!width||!height) return;
  const ratio=Math.min(2,window.devicePixelRatio||1);
  canvas.width=Math.round(width*ratio);canvas.height=Math.round(height*ratio);
  const ctx=canvas.getContext('2d');
  if (!ctx) return fallback();
  ctx.scale(ratio,ratio);
  const scale=Math.max(width/mapImage.naturalWidth,height/mapImage.naturalHeight);
  const w=mapImage.naturalWidth*scale,h=mapImage.naturalHeight*scale;
  const points=zones.map(z=>mapPoint(z.center));
  if (points.some(p=>!p)) return fallback();
  const offset=(arr,size,limit)=>Math.min(0,Math.max(limit-size,limit/2-(Math.max(...arr)+Math.min(...arr))*size/2));
  const dx=offset(points.map(p=>p.x),w,width),dy=offset(points.map(p=>p.y),h,height);
  ctx.drawImage(mapImage,dx,dy,w,h);
  const styles=getComputedStyle(canvas);
  const color=name=>styles.getPropertyValue(name).trim();
  const occupied=[];
  ctx.font='600 12px Inter, NotoArabic, sans-serif';
  const pins=points.map((p,i)=>({x:dx+p.x*w,y:dy+p.y*h,z:zones[i]}));
  const labels=[];
  for(const {x,y,z} of pins) {
    if(x<8||x>width-8||y<8||y>height-15) return fallback();
    const name=zoneName(z), n=fmt(z.initial_vehicles);
    const short=name.length>20?name.slice(0,18)+'…':name;
    const label=short+'  ·  '+n;
    const ww=Math.ceil(ctx.measureText(label).width)+24,hh=32;
    const boxes=[[x-ww/2,y-48],[x+17,y-16],[x-ww-17,y-16],[x-ww/2,y+16],[x-ww-15,y-47],[x+15,y-47]];
    const placement=boxes.find(([a,b])=>a>=6&&a+ww<=width-6&&b>=6&&b+hh<=height-22&&
      !occupied.some(o=>a<o.r+3&&a+ww>o.l-3&&b<o.b+3&&b+hh>o.t-3)&&
      !pins.some(p=>p.x>a-12&&p.x<a+ww+12&&p.y>b-12&&p.y<b+hh+12));
    if (!placement) return fallback();
    const [a,b]=placement;
    occupied.push({l:a,t:b,r:a+ww,b:b+hh});
    labels.push({a,b,ww,hh,label,x,y});
  }
  for(const {x,y,a,b,ww,hh,label} of labels) {
    ctx.fillStyle=color('--halo');ctx.beginPath();ctx.arc(x,y,16,0,Math.PI*2);ctx.fill();
    ctx.fillStyle=color('--pin');ctx.strokeStyle='#fff';ctx.lineWidth=2.5;
    ctx.beginPath();ctx.arc(x,y,6.5,0,Math.PI*2);ctx.fill();ctx.stroke();
    ctx.save();ctx.shadowColor='rgba(20,30,60,.17)';ctx.shadowBlur=10;ctx.shadowOffsetY=3;
    ctx.fillStyle=color('--surface');ctx.beginPath();ctx.roundRect(a,b,ww,hh,16);ctx.fill();ctx.restore();
    ctx.fillStyle=color('--text');ctx.textAlign='center';ctx.textBaseline='middle';ctx.direction=s.lang==='ar'?'rtl':'ltr';
    ctx.fillText(label,a+ww/2,b+hh/2);
  }
}
function listInstead() {
  $('map-tabs').hidden=true; $('cc-map').hidden=true; $('cc-zones').classList.remove('sr');
}
function setMapMode() {
  const zones=s.detail?.scenario?.zones;
  if(!zones?.length || zones.some(z=>!mapPoint(z.center)) || (mapImage.complete&&!mapImage.naturalWidth))return listInstead();
  $('map-tabs').hidden=false;
  $('show-map').setAttribute('aria-pressed',String(mapPreference));
  $('show-list').setAttribute('aria-pressed',String(!mapPreference));
  $('cc-zones').classList.toggle('sr',mapPreference);$('cc-map').hidden=!mapPreference;
  drawAllocation();
}
function renderAllocation(zones,fleet) {
  $('cc-zones').replaceChildren(...zones.map(z=>{
    const row=el('div',undefined,'zone-row'),bar=el('progress');
    bar.max=fleet;bar.value=z.initial_vehicles;bar.setAttribute('aria-label',zoneName(z));
    row.append(el('bdi',zoneName(z)),el('span',fmt(z.initial_vehicles)),bar);return row;
  }));
  setMapMode();
}
function showMetric(metric) {
  const {key,baseline,spector,delta,n,ci}=metric;
  const scale=Math.max(baseline??0,spector??0,1);
  const format=new Intl.NumberFormat(numberLocale(s.lang),{maximumFractionDigits:key==='rate'?5:3});
  const units=unitKeys[key]?' '+tr(unitKeys[key]):'';
  text('metric-title',tr(key));
  text('metric-context',s.detail.scenario_name+' · '+tr('synthetic'));
  const rows=[['Spector',spector],[tr('baseline'),baseline]];
  $('metric-rows').replaceChildren(...rows.map(([label,v])=>{
    const row=el('div'),line=el('div',undefined,'metric-line');
    line.append(el('span',label),el('strong',v===null?tr('missingMeasure'):format.format(v)+units));row.append(line);
    if(v!==null){
      const bar=el('progress');bar.max=scale;bar.value=v;bar.setAttribute('aria-hidden','true');row.append(bar);
    }
    return row;
  }));
  const diffUnit=key==='rate'?' '+tr('points'):units;
  text('metric-result',tr('deltaLabel')+' · '+(delta===null?'—':(delta>0?'+':'')+format.format(delta)+diffUnit));
  const notes=[];
  if(key==='wait')notes.push(tr(s.detail.twin?'p95Boarded':'p95Assigned'));
  if(n!==undefined)notes.push(tr('baseOnly'),tr('sampleSize')+' '+fmt(n));
  if(ci&&ci.every(Number.isFinite))notes.push(tr('pairedCI')+' '+format.format(ci[0])+' … '+format.format(ci[1])+diffUnit);
  text('metric-interval',notes.join(' · '));
  $('metric-dialog').showModal();
}
function metricCard(metric) {
  const {key,baseline,spector,delta,n}=metric;
  const tile=el('button',undefined,'cc-tile '+key);
  tile.type='button';tile.setAttribute('aria-haspopup','dialog');
  tile.addEventListener('click',()=>showMetric(metric));
  const heading=el('div',undefined,'tile-heading');
  heading.append(icon(metricGlyphs[key]),el('span',tr(key)));
  const value=el('div',fmt(spector),'cc-value');
  if(unitKeys[key]&&spector!==null)value.append(el('small',' '+tr(unitKeys[key])));
  const line=el('div',undefined,'cc-delta');
  const changeText=delta===null?'—':(delta===0?tr('noChange'):
    (delta>0?'+':'')+new Intl.NumberFormat(numberLocale(s.lang),{maximumFractionDigits:key==='rate'?5:3}).format(delta)+(key==='rate'?' '+tr('points'):''));
  const badge=el('bdi',changeText);
  if(delta!==null && delta!==0)badge.className=(['trips','rate'].includes(key)===(delta>0))?'positive':'negative';
  line.append(badge,el('span',tr('vsBase')+' '+fmt(baseline)));
  if(n!==undefined)line.append(el('bdi','n='+fmt(n)));
  tile.append(heading,value,line);
  return tile;
}
function displayFacts(d) {
  const r=d.report,bench=r.report_kind==='paired_benchmark';
  const rows=[['\uf36f','fleet',fmt(d.fleet_size)],['\uf741',bench?'benchVisits':'requests',fmt(d.total_requests)],
    ['\uf868','horizon',fmt(d.scenario.phases.reduce((sum,p)=>sum+p.duration_seconds,0)/3600)],
    ['\uf61a','zones',fmt(d.scenario.zones.length)],['\uf5ec','seed',fmt(d.seed)]];
  $('cc-facts').replaceChildren(...rows.map(([glyph,key,v])=>{
    const row=el('div'),dt=el('dt');dt.append(icon(glyph),el('span',tr(key)));row.append(dt,el('dd',v));return row;
  }));
}
function renderOverview() {
  if (!s.config) {
    for(const id of ['cc-run','cc-rows','cc-facts','cc-metrics','cc-zones'])$(id).replaceChildren();
    $('cc-canvas').width=0; $('cc-ready').hidden=true; $('cc-recent').hidden=true;
    overviewKey='';registryLoaded=false;detailFailure=null;lastSelection=null;mapPreference=true;return;
  }
  if(s.view!=='overview')return;
  const row=s.runs.find(r=>r.run_id===s.selected);
  if($('metric-dialog').open && (!row || row.status!=='completed' || !sameRun(row,s.detail)))$('metric-dialog').close();
  const key=JSON.stringify([s.lang,registryLoaded,s.selected,detailFailure,s.detail?.run_id,s.detail?.status,
    $('connection').dataset.key,s.runs.map(r=>[r.run_id,r.status,r.processed_requests,r.cancellation_requested,r.scenario_sha256])]);
  if (key===overviewKey) return;
  overviewKey=key;
  if(lastSelection!==s.selected){mapPreference=true;lastSelection=s.selected;}
  $('cc-stale').hidden=$('connection').dataset.key!=='degraded';
  text('cc-stale',tr('stale'));
  $('cc-pick').hidden=!row;
  const state=overviewState(row,s.detail,detailFailure,registryLoaded);
  $('cc-state').hidden=state==='ready';$('cc-ready').hidden=state!=='ready';
  $('cc-recent').hidden=!s.runs.length;
  const options=s.runs.map(r=>new Option(r.scenario_name+' · '+r.run_id.slice(0,8),r.run_id));
  const picker=$('cc-run');
  if(options.length!==picker.length || options.some((o,i)=>o.value!==picker.options[i].value||o.text!==picker.options[i].text))picker.replaceChildren(...options);
  if(picker.value!==(s.selected||''))picker.value=s.selected||'';
  $('cc-status').dataset.status=row?.status||'';
  text('cc-status',row?tr(row.cancellation_requested&&active(row)?'cancelling':row.status):'');
  const focused=document.activeElement?.dataset?.summaryId;
  $('cc-rows').replaceChildren(...s.runs.slice(0,3).map(run=>{
    const button=el('button',undefined,'recent-run');
    button.type='button';button.dataset.summaryId=run.run_id;
    const label=el('div');label.append(el('bdi',run.scenario_name),el('small',date(run.created_at_ms)+' · '+run.run_id.slice(0,8)));
    const pill=el('span',tr(run.status),'badge');pill.dataset.status=run.status;
    button.append(icon(run.benchmark?'\uf5c5':run.twin?'\uf61a':'\uf89a'),label,pill,icon('\uf3d3'));
    button.lastChild.classList.add('directional');
    button.addEventListener('click',()=>refreshSelection(run.run_id));
    return button;
  }));
  if(focused)Array.from($('cc-rows').children).find(b=>b.dataset.summaryId===focused)?.focus({preventScroll:true});
  if(state!=='ready'){
    const issue=['invalid','unavailable','failed'].includes(state);
    const stale=$('connection').dataset.key==='degraded';
    text('state-icon',issue||stale?'\uf660':state==='empty'?'\uf61a':'\uf4be');
    text('cc-message',tr(state==='loading'&&stale?'network':state==='empty'?'noRuns':state==='invalid'?'reportMismatch':state==='loading'?'loadingRun':state==='unavailable'?'detailFailed':state));
    const p=progress(row);$('cc-progress').hidden=!active(row);$('cc-progress').max=p.max;$('cc-progress').value=p.value;
    text('cc-explain',active(row)?fmt(p.value)+' / '+fmt(p.max)+' '+tr(row.benchmark?'benchVisits':'processed'):
      state==='empty'?tr('firstRun'):row?.error_code||'');
    $('cc-retry').hidden=!stale&&!['invalid','unavailable'].includes(state);
    return;
  }
  const d=s.detail,r=d.report;
  const bench=r.report_kind==='paired_benchmark';
  const hybrid=r.report_kind==='hybrid_twin'||r.mode==='hybrid_twin';
  const points=overviewMetrics(d);
  $('cc-metrics').replaceChildren(...points.map(metricCard));
  text('cc-method',[tr('direction'),bench?tr('baseOnly'):'',tr(hybrid?'p95Boarded':'p95Assigned'),
      tr(d.spatial?'pinnedMode':'assumed')].filter(Boolean).join(' · '));
  displayFacts(d);renderAllocation(d.scenario.zones,d.fleet_size);
}
function setupShell(){
  $('metric-dialog').addEventListener('click',e=>{
    const b=$('metric-dialog').getBoundingClientRect();
    if(e.target===$('metric-dialog')&&(e.clientX<b.left||e.clientX>b.right||e.clientY<b.top||e.clientY>b.bottom))$('metric-dialog').close();
  });
  $('theme').addEventListener('click',()=>{manualTheme=true;applyAppearance(document.documentElement.dataset.theme!=='dark');});
  appearance.addEventListener('change',e=>{if(!manualTheme)applyAppearance(e.matches);});
  mapImage.onload=()=>{if(s.view==='overview'&&!$('cc-ready').hidden)setMapMode();};
  mapImage.onerror=listInstead;
  applyAppearance(appearance.matches);
  document.fonts.ready.then(drawAllocation);
  document.fonts.addEventListener('loadingdone',drawAllocation);
  let panelWidth=0;
  new ResizeObserver(([e])=>{
    const w=e.contentRect.width;
    if(w!==panelWidth&&w>0&&!$('cc-ready').hidden){panelWidth=w;setMapMode();}
  }).observe(document.querySelector('.allocation'));
  $('show-map').addEventListener('click',()=>{mapPreference=true;setMapMode();});
  $('show-list').addEventListener('click',()=>{mapPreference=false;setMapMode();});
  $('cc-new').addEventListener('click',()=>setView('studio'));
  $('cc-all').addEventListener('click',()=>setView('history'));
  $('cc-proof').addEventListener('click',()=>setView('report'));
  $('cc-retry').addEventListener('click',()=>{s.detail=null;detailFailure=null;overviewKey='';render();schedulePoll(s.epoch,0);});
  $('cc-run').addEventListener('change',e=>refreshSelection(e.target.value));
}

const studio=createStudio({s,$,tr,el,text,fmt,zoneName,mapPoint,mapImage,drawZoneMap,
  refresh:()=>{renderPreview();renderControls();},commit:adopt,resetPreset,genChanged});
function refreshTwinSelection(id){
  if(!s.runs.some(run=>run.run_id===id&&run.twin&&!run.benchmark&&run.status==='completed'))return;
  s.selected=id;s.detail=null;detailFailure=null;
  render();void loadDetail(id);
}
function openTwinEditor(){
  setView('studio');
  if(!$('tab-settings').disabled&&!$('simulation-mode').disabled){
    $('tab-settings').click();
    $('simulation-mode').value='twin';
    $('bench-enabled').checked=false;
    renderControls();
    $('simulation-mode').focus();
  }
}
const player=createTwin({s,$,tr,el,text,fmt,zoneName,mapImage,select:refreshTwinSelection,
  showStudio:openTwinEditor,showReport:()=>setView('report'),
  retry:()=>{detailFailure=null;s.detail=null;render();schedulePoll(s.epoch,0);},failed:()=>detailFailure});
for(const id of ['cc-twin','report-twin'])$(id).addEventListener('click',()=>setView('twin'));
function prepareExperiment(){
  setView('studio');
  if($('tab-settings').disabled||$('bench-enabled').disabled)return;
  $('tab-settings').click();
  $('bench-enabled').checked=true;
  if(!$('econ-enabled').disabled)$('econ-enabled').checked=true;
  if(!$('simulation-mode').disabled)$('simulation-mode').value='twin';
  renderControls();
  $('bench-repetitions').focus();
}
const experiments=createExperiment({s,$,tr,el,text,fmt,
  select(id){
    if(!s.runs.some(r=>r.run_id===id&&r.benchmark&&r.status==='completed'))return;
    s.selected=id;s.detail=null;detailFailure=null;render();void loadDetail(id);
  },
  showStudio:prepareExperiment,showReport:()=>setView('report'),
  retry:()=>{detailFailure=null;s.detail=null;render();schedulePoll(s.epoch,0);},
  failed:()=>detailFailure});
for(const id of ['cc-experiment','report-experiment'])$(id).addEventListener('click',()=>setView('experiment'));
const monitor=createPerformance({s,$,tr,el,text,fmt,request,
  select(id){
    if(!s.runs.some(r=>r.run_id===id))return;
    s.selected=id;s.detail=null;detailFailure=null;render();
    if(s.runs.find(r=>r.run_id===id)?.status==='completed')void loadDetail(id);
  },
  accepted(row){
    s.mutation++;upsert(row);
    if(s.view==='performance'){s.selected=row.run_id;s.detail=null;detailFailure=null;}
    render();schedulePoll(s.epoch,0);
  },
  cancelRun:cancel,showReport:()=>setView('report')});
$('studio-perf').addEventListener('click',()=>setView('performance'));
const center=createEvidence({s,$,tr,el,text,fmt,request,
  select(id){
    if(!s.runs.some(r=>r.run_id===id&&r.status==='completed'))return;
    s.selected=id;s.detail=null;detailFailure=null;render();void loadDetail(id);
  },failed:()=>detailFailure});
const mapReview=createMapReview({$,language:()=>s.lang,active:()=>Boolean(s.token)});
setupShell();
translate();
