# CoI modding — verified API notes (2026-11-02)

Facts below were taken from **shipped, working mods and official MaFi
sources**, not inferred. Collected after Philip pointed out the material
had to exist publicly. Local copies of the community sources are under
`../vendor/community/` (reference only — do not modify or redistribute).

## Sources

- Official modding repo + README: `../vendor/Captain-of-industry-modding/`
  (lifecycle, manifest fields incl. `can_add_to_saved_game`,
  `mod_dependencies`, deploy targets, COI_ROOT setup).
- Captain's Diary #57 (coigame.com/Blog/cd-57): the `[WebRoute]` pattern —
  a method on a global dependency returning string/HTML/JSON/binary.
- Changelog v0.8.8, Modding section (coigame.com/Changelog): "Mods can
  serve web API routes by marking a method of a global dependency with
  [WebRoute], or register routes of other objects with RegisterRoute."
  Also: JsonWriter (fluent) replaces WebJsonWriter; key bindings can be
  added in IMod.Initialize or a global dependency's constructor;
  IPlainProductBuffer / IMixedProductBuffer are the 0.8.8 buffer
  interfaces; [CheatCommand] fails outside sandbox.
- Community mods (GitHub, cloned to `../vendor/community/`):
  iScripters/CoI_PriorityManager, FelixZett/captain-of-industry-data-exporter,
  Jagg111/COI-ResearchQueue, shuntianyifang/coi-balancer,
  DoubleMa/DoubleQoLMod.

## The IMod contract (verified in 4 independent mods)

```csharp
public sealed class MyMod : IMod {
    public MyMod(ModManifest manifest) { Manifest = manifest; JsonConfig = new ModJsonConfig(this); }
    public ModManifest Manifest { get; }
    public bool IsUiOnly => false;
    public Option<IConfig> ModConfig => Option<IConfig>.None;
    public ModJsonConfig JsonConfig { get; }
    public void RegisterPrototypes(ProtoRegistrator registrator) { }
    public void RegisterDependencies(DependencyResolverBuilder depBuilder, ProtosDb protosDb, bool gameWasLoaded)
    {
        depBuilder.RegisterDependency<MyService>().AsSelf();
    }
    public void EarlyInit(DependencyResolver resolver) { }
    public void Initialize(DependencyResolver resolver, bool gameWasLoaded) { }
    public void MigrateJsonConfig(VersionSlim savedVersion, Dict<string, object> savedValues) { }
    public void Dispose() { }
}
```

- Namespaces: `IMod`, `ModManifest`, `ModJsonConfig` ∈ `Mafi.Core.Mods`;
  `ProtosDb` ∈ `Mafi.Core.Prototypes`; `DependencyResolver`,
  `DependencyResolverBuilder`, `Option`, `GlobalDependency`,
  `RegistrationMode` ∈ root `Mafi`; `Dict` ∈ `Mafi.Collections`.
- The bool in RegisterDependencies/Initialize is `gameWasLoaded`
  (new game vs loaded save) — initialization must cover both.
- **DataOnlyMod hybrid** (BalancerPlanner): `class X : DataOnlyMod, IMod`
  with *explicit* `IMod.RegisterDependencies` / `IMod.Initialize` /
  `IMod.IsUiOnly` / `IDisposable.Dispose` members — DataOnlyMod alone
  exposes no dependency registration. CoiBridge uses this shape.
- Registration alternatives, both seen in shipped mods:
  `depBuilder.RegisterDependency<T>().AsSelf()` (PriorityManager),
  `depBuilder.RegisterAllTypesImplementing<TInterface>(assembly)`
  (CaptainOfCheats), and the `[GlobalDependency(RegistrationMode.AsEverything)]`
  attribute on the service class itself (PriorityManager controllers —
  which ALSO register explicitly; belt and braces).
- Resolution: `resolver.Resolve<T>()` generic and
  `resolver.Resolve(typeof(T))` non-generic are both used.
  `resolver.Resolve<IGameLoopEvents>().RegisterRendererInitState(this, cb)`
  is the renderer-init hook (IGameLoopEvents ∈ Mafi.Core.GameLoop).

## Verified game services for M2

- **Entities**: `IEntitiesManager` ∈ `Mafi.Core.Entities` — global
  dependency; `.Entities` enumerable of `IEntity`;
  `TryGetEntity(new EntityId(int), out T)`. Concrete `EntitiesManager`
  is directly resolvable and offers `GetAllEntitiesOfType<LayoutEntity>()`
  (coi-balancer reads whole factory snapshots this way). Entities expose
  `Id` (EntityId), `Prototype.Id`, `IsDestroyed`, `IsConstructed`,
  `IsPaused`; `Machine` (Mafi.Core.Factory.Machines) adds `CurrentState`,
  `RecipesAssigned`, `PowerRequired`. → the census + entity directory.
- **Research**: `ResearchManager` ∈ `Mafi.Core.Research` — global
  dependency, constructor-injected in ResearchQueue's controller.
  Public `CurrentResearch` property returns `Option<ResearchNode>`;
  the queue is a private field (`m_researchQueue`), nodes can be cast to
  `IResearchNodeFriend` (CancelResearch etc.). Public queue read surface
  TBD from the bridge discovery report.
- **Protos**: `ProtosDb` resolvable (`resolver.Resolve(typeof(ProtosDb))`);
  `protosDb.Filter<T>()` used for catalogues. Exporter also resolves
  `GameDifficultyConfig` and `AssetsDb` the same way.
- **Not yet found in community code**: a train-network manager surface
  and a population/settlement service. The bridge `/debug/services`
  discovery report is the tool for those two.

## Verified against the shipped assemblies (2026-11-02, game 0.8.8)

Philip supplied `Mafi*.dll` from his install (there is NO
Assembly-CSharp.dll — all game code lives in the Mafi assemblies).
Decompiled with ilspycmd; the assemblies live in
`~/workspace/coi-companion/refs/` (reference only, never shipped).

- **`[WebRoute]` is `Mafi.Core.WebApi.WebRouteAttribute`** — the earlier
  guess was right about the namespace, wrong about the shape: the
  constructor is `(string path, WebRouteStage stage, string method =
  "GET", string description = "")` — **stage is required**. Diary #57's
  one-argument snippet is illustrative, not literal.
- `WebRouteStage` enum: `Background, Sim, Sync, Main`.
- Handlers return **`WebRouteResponse`** (Mafi.Core.WebApi): factories
  `.Json(string, int status = 200)`, `.Text`, `.Html`, `.Bytes`.
  (Plain-string returns also exist per the diary, but game code uses
  WebRouteResponse throughout.)
- The game's own `DemoDashboard` is the reference shape:
  `[GlobalDependency(RegistrationMode.AsSelf, false, false)]` internal
  class, **private** handler methods returning WebRouteResponse.
- **Registration mechanics**: `WebApiServer` (public, itself a global
  dependency AsSelf) keeps a `WebRouter`; on first start,
  `scanAllRoutes()` calls `AddRoutesOf(instance)` for **every instance
  in `DependencyResolver.AllResolvedInstances`**. So a mod's routes go
  live iff an instance of the route class has been resolved before the
  server starts. CoiBridgeMod.Initialize resolves BridgeRoutes; if the
  server is already running, Initialize calls the public
  `WebApiServer.ScanObjectForRoutes(object)` directly (returns count).
  Also public: `RegisterRoute(path, stage, Delegate, method, desc)`,
  `UnregisterRoute`, `UnregisterRoutesOf`, `IsRunning`, `Started` /
  `Stopped` events.
- `GlobalDependencyAttribute(RegistrationMode, bool onlyInDebug =
  false, bool onlyInDevOnly = false)`; `RegistrationMode` is [Flags]:
  AsSelf = 1, AsAllInterfaces = 2, AsEverything = 3.
- `DataOnlyMod` in this build: `RegisterDependencies` and `Initialize`
  are **non-virtual** no-ops; `RegisterPrototypes` is **abstract**;
  `EarlyInit` virtual. A DataOnlyMod + explicit-IMod hybrid (the
  BalancerPlanner shape) is therefore required, as built.
- `DependencyResolver`: `Resolve<T>()`, `Resolve(Type)`,
  `TryResolve<T>(out T)`, `AllResolvedInstances`.
  `DependencyResolverBuilder.RegisterDependency<T>()` returns a
  `DependencyRegistrar` with `.AsSelf()`, `.AsAllInterfaces()`,
  `.As<T>()`. `Mafi.Log` is the logging class (root namespace).
- **Build proof**: CoiBridge v0.4.0 compiled on the VM against these
  assemblies (`bridge/vm-build/build.sh`) — 0 warnings, 0 errors —
  and packaged as `dist/CoiBridge-mod-0.4.0.zip`. First in-game run is
  still Philip's to confirm.

## Recon round 2 (2026-11-03 overnight)

Three read surfaces hunted in the shipped assemblies (reflection harness
`bridge/recon/` + ilspycmd decompiles of `refs/Mafi.Core.dll` /
`refs/Mafi.dll`). All three RESOLVED; implemented in CoiBridge v0.6.1.

### (a) Per-entity priority values — RESOLVED

- The commands live in `Mafi.Core.Entities.Commands`:
  `SetGeneralPriorityCmd{EntityId, Priority}`,
  `SetCustomPriorityCmd{EntityId, PriorityId(string), Priority}`,
  `SetGlobalPriorityCmd{PriorityId, Priority}` (global, not per-entity).
  Both per-entity commands are processed by
  `Mafi.Core.Entities.EntitiesCommandsProcessor`:
  `Invoke(SetGeneralPriorityCmd)` does
  `TryGetEntity<IEntityWithGeneralPriority>(cmd.EntityId)` →
  `entity.SetGeneralPriority(cmd.Priority)` (the extension in
  `Mafi.Core.Entities.Priorities.EntityWithGeneralPriorityExtensions`,
  which forwards to `IEntityWithGeneralPriorityFriend.SetGeneralPriorityInternal`
  after a `GeneralPriorities.AssertAssignableRange` check, range 0–14);
  `Invoke(SetCustomPriorityCmd)` does
  `TryGetEntity<IEntityWithCustomPriority>(...)` →
  `entity.SetCustomPriority(cmd.PriorityId, cmd.Priority)`.
- **General priority storage**: `Mafi.Core.Entities.Priorities.IEntityWithGeneralPriority`
  exposes `int GeneralPriority { get; }` (+ `IsGeneralPriorityVisible`,
  `IsCargoAffectedByGeneralPriority`). The value lives on the base class
  `Mafi.Core.Entities.Static.Layout.LayoutEntity` (implements the
  interface + the Friend interface): public `GeneralPriority` getter,
  private setter, initialised in the ctor from
  `proto.Costs.DefaultPriority` and persisted in `SerializeData`.
  `Mafi.Core.Prototypes.EntityCosts.DefaultPriority` is a public readonly
  int field (ctor default 9; `GeneralPriorities.DEFAULT = 9`,
  `HIGH = 8`, assignable range 0–14, `LOWEST_PRIORITY = 15`,
  `IGNORE = 16`). So "non-default" per entity =
  `GeneralPriority != Prototype.Costs.DefaultPriority` — a per-proto
  default, not one global constant. Every LayoutEntity (machines,
  storages, transports' endpoints, buildings…) carries it; there is no
  PrioritiesManager keyed by entity id.
- **Custom priorities**: `IEntityWithCustomPriority` offers
  `GetCustomPriority(string id)` / `IsCustomPriorityVisible(string id)` /
  `SetCustomPriority(string id, int)`. There is **no enumeration surface
  for the ids** — the id set is per-class knowledge, and `Storage`'s
  implementation calls `Assert.Fail` on an unknown id, so blind probing
  of arbitrary entities is unsafe. The one fully verified implementer is
  `Mafi.Core.Buildings.Storages.Storage`: ids are the consts
  `IMPORT_PRIO_ID = "ImportPrio"` and `EXPORT_PRIO_ID = "ExportPrio"`,
  backed by the public typed properties `int ImportPriority` /
  `int ExportPriority` (both default 8 in the ctor). `TradeDock` also
  implements the interface (`CARGO_EXPORT_PRIO_ID`), not read in v0.6.1.
- **Route shape (v0.6.1)**: census JSON gains a compact `"priorities"`
  object `{entityId: generalPriority}` containing ONLY entities whose
  value differs from their proto default (keeps the 12.5k-entity census
  lean); storage rows gain `generalPriority` on every row plus
  `importPriority` / `exportPriority` for concrete `Storage` rows.

### (b) Storage slider values — RESOLVED

- `StorageSetSliderStepCmd{StorageId, ImportStep, ExportStep,
  TransportFrom, TransportUntil}` — all four are plain `int` fields in
  the shipped build (not nullable); the processor
  `Mafi.Core.Buildings.Storages.StorageCommandsProcessor.Invoke(...)`
  treats a negative value as "leave unchanged" and otherwise calls
  `entity.SetImportStep / SetExportStep / SetTransportFromStep /
  SetTransportUntilStep` with `LogisticsBuffer.ClampStepOfCmd` applied
  (clamps only above 10; steps are 0–10, `LogisticsBuffer.MAX_STEPS = 10`).
- The processor resolves the entity as the **concrete**
  `Mafi.Core.Buildings.Storages.Storage`, NOT `StorageBase` — and indeed
  the readable state lives on `Storage` (the existing bridge scan walks
  `StorageBase`, which has none of it):
  - `Percent ImportUntilPercent` → delegates to
    `Buffer.Value.ImportUntilPercent` (`LogisticsBuffer`);
  - `Percent ExportFromPercent` → delegates to
    `Buffer.Value.ExportFromPercent`;
  - `Percent TransportFromPercent` / `Percent TransportUntilPercent` →
    auto-properties on `Storage` itself (defaults 0% / 100%).
  `LogisticsBuffer` (`Mafi.Core.Buildings.Storages`) stores only the two
  percents; its `SetImportStep(int)` does
  `ImportUntilPercent = step * SingleStep` with
  `SingleStep = Percent.Hundred / 10` (10%), and symmetrically for
  export; `Storage.SetTransportFromStep(int)` does
  `TransportFromPercent = step * Percent.Hundred / 10`. There is **no
  stored step integer anywhere** — the step is exactly
  `percent / 10%`, i.e. `Percent.RawValue / 10000`
  (`Mafi.Percent`: `public readonly int RawValue`, Hundred = 100000 raw).
  Semantics: import step = "trucks keep importing until this full"
  (ImportUntil), export step = "trucks keep emptying from this full"
  (ExportFrom); setting one side resets the other (import > 0 forces
  ExportFrom back to 100%, and vice versa), and `CleaningMode` zeroes
  both — the derived steps remain exact because every write goes
  through a step setter.
- **Route shape (v0.6.1)**: storage rows for concrete `Storage` gain
  `importStep`, `exportStep`, `transportFrom`, `transportUntil`
  (derived steps 0–10) plus the four `*PercentRaw` values
  (`importUntilPercentRaw`, `exportFromPercentRaw`,
  `transportFromPercentRaw`, `transportUntilPercentRaw`) so the
  companion can verify the derivation against the live Percent scale.
  Non-`Storage` `StorageBase` rows omit the slider fields.

### (c) Quick-trade provider enumeration — RESOLVED

- Owner: `Mafi.Core.World.WorldMapManager` —
  `[GlobalDependency(RegistrationMode.AsEverything)]`, public
  `IIndexable<QuickTradeProvider> AllQuickTrades` backed by a private
  `Lyst<QuickTradeProvider> m_allQuickTrades`. The manager also
  processes `QuickTradeCmd` by matching
  `x.Prototype.Id == cmd.TradeId` over that same collection, confirming
  it is the canonical provider set. No separate QuickTradesManager
  exists; settlements do not own providers (each provider holds a
  private `WorldMapVillage` reference, but enumeration is the
  manager's). `IIndexable<T>` ∈
  `Mafi.Collections.ReadonlyCollections` — same shape as
  `TrainLinesManager.Lines`, foreach-able, with `Count` via
  `ICollectionWithCount`.
- Provider: `Mafi.Core.World.QuickTrade.QuickTradeProvider` — public
  field `QuickTradePairProto Prototype` (a `Proto`, so
  `Prototype.Id.Value` is the trade id string), public field
  `Upoints UpointsCost`, `int CurrentStep { get; private set; }`,
  `bool IsSoldOut => CurrentStep >= Prototype.MaxSteps`,
  `bool HasPriceIncreased` (compares this step's pay quantity against
  the proto's), pure getters `GetProductToBuy()` /
  `GetProductToPayWith()` returning `Mafi.Core.ProductQuantity`
  (struct with public fields `ProductProto Product`,
  `Quantity Quantity` → `Product.Id.Value`, `Quantity.Value`), and
  `GetCooldownForCurrentStep()`. `CanAfford` in this build is
  `CanAfford(out LocStrFormatted error)` (not parameterless) and is
  NOT used by the route — the route sticks to the pure value reads.
- Value types: `Mafi.Upoints` is a struct with public field
  `Fix32 Value`; `Mafi.Fix32` has `public readonly int RawValue`
  (FRACTION_RANGE 1024). So the unity cost raw is
  `provider.UpointsCost.Value.RawValue` — the same
  `.Value.RawValue` chain v0.6 already compiles for
  `ContractProto.UpointsPerMonth`.
- **Route shape (v0.6.1)**: `GET /coi/v1/quick-trades` in
  `BridgeRoutesV6` (WorldMapManager constructor-injected alongside the
  existing four managers, so a resolution failure still only costs the
  V6 class), returning per provider: `id` (proto id), `productToBuy`
  / `productToPayWith` as `{product, quantity}`, `upointsCostRaw`,
  `currentStep`, `maxSteps`, `isSoldOut`, `hasPriceIncreased`.

## Recon round 3 (2026-11-03 morning) — research ids + power, CoiBridge v0.6.2

Two small read additions closing the game-plan format's G1/G2 gaps.
Both verified in the shipped assemblies (recon harness + ilspycmd)
before coding; v0.6.2 built 0 errors / 0 warnings and staged in
dist/ (no upload — Addendum VIII window).

### (d) Completed-research id list — RESOLVED (gap G1)

- `ResearchManager.ResearchedNodes` is `IIndexable<ResearchNode>` —
  the same element type and shape as `ResearchQueue`, which the
  v0.5 research route already enumerates. Each node exposes
  `Proto.Id.Value` (the string id the companion's research_ids.txt
  uses).
- **Route shape (v0.6.2)**: the existing `/coi/v1/research` handler
  gains a `"researched":[...]` array of those ids, alongside the
  pre-existing `researchedCount`. Route extended in place (the
  research handler lives in `BridgeRoutes`, the v0.5 class — this
  was an extension of an existing route, not a new family).

### (e) Electric power state — RESOLVED (gap G2); no battery surface exists

- Manager: `Mafi.Core.Factory.ElectricPower.ElectricityManager` —
  `[GlobalDependency(RegistrationMode.AsEverything)]`, sealed,
  implements `IElectricityManager`. Constructor-injectable exactly
  like the other managers; v0.6.2 injects it into `BridgeRoutesV6`
  (so a resolution failure still only costs the V6 class).
- Exact this-tick aggregates (all `Mafi.Electricity`):
  `GeneratedThisTick`, `ConsumedThisTick`, `DemandedThisTick`,
  `SurplusDemandedThisTick`, `GenerationCapacityThisTick`,
  `MaxGenerationCapacity`, `WastedElectricityThisTick`, plus
  `GeneratorsCount` / `ConsumersCount` (int).
- **`Electricity.Value` is exact kW** — `OneKw => new Electricity(1)`
  and `Quantity => new Quantity(Value)` in the shipped struct
  (`Mafi.Electricity` ∈ Mafi.Core.dll). No FRACTION_RANGE, no
  scaling: the route reports `.Value` directly as kW.
- **Battery / electricity storage: NO manager surface exists.**
  Name recon across Mafi.Core.dll + Mafi.Base.dll found no
  `*Battery*`, `*ElectricityStorage*` or electricity
  `*Accumulator*` type (only `RecyclablesAccumulator`, unrelated).
  CoI stores energy as steam in thermal-storage buildings
  (`Mafi.Base.Prototypes.Buildings.ThermalStorages.ThermalStorage`)
  — a product buffer, already visible via vanilla product stats /
  bridge storages, not an electricity aggregate. The route
  therefore has no storage field; do not invent one.
- Deliberately NOT read: `ProductionStats` / `ConsumptionStats` /
  `GenerationCapacityStats` and the per-proto
  `GetProductionStatsPerProto()` / `GetConsumptionStatsPerProto()`
  — all wrap `ElectricityAvgStats`, a time-averaged raw encoding
  that has not been cross-checked against the in-game UI. Same
  discipline as the v0.5 train counters: no undecoded averages.
- **Route shape (v0.6.2)**: `GET /coi/v1/power` in
  `BridgeRoutesV6`, Guard-wrapped, returning `generatedKw`,
  `consumedKw`, `demandedKw`, `surplusDemandedKw`,
  `generationCapacityKw`, `maxGenerationCapacityKw`, `wastedKw`,
  `balanceKw` (generated − consumed, computed in the handler),
  `generators`, `consumers`. Values are this-tick snapshots —
  callers wanting trends should sample, as with all bridge reads.

## Recon round 4 (2026-11-03) — decoder recon pack (ready to decode): ElectricityAvgStats, train activity/travel counters, custom-priority ids

**PREPARATION ONLY — THIS IS NOT VERIFIED DECODING.** Everything in
this round comes from OFFLINE assembly recon alone (ilspycmd
decompiles + a reflection scan over `refs/Mafi.Core.dll`,
`refs/Mafi.Base.dll`, `refs/Mafi.dll`, `refs/Mafi.Unity.dll`; the game
was off and nothing here has been compared against a running game).
This pack exists so a future live cross-check can confirm or refute
each reading quickly. Every claim is marked
**VERIFIED-FROM-ASSEMBLY** (the code was seen) or **INFERRED** (a
reading of that code). No route was built from this round; the
round-3 discipline stands — no undecoded averages in the bridge.

### (a) ElectricityAvgStats — full layout; raw = kW, history lives in four RLE rings

- **Name correction — VERIFIED-FROM-ASSEMBLY**: the type is
  `Mafi.Core.Stats.ElectricityAvgStats` (namespace `Mafi.Core.Stats`,
  NOT `Mafi.Core.Factory.ElectricPower` — that namespace holds the
  consumer, `ElectricityManager`). Sealed class, **no fields or
  constants of its own**; everything is inherited:
  `ElectricityAvgStats : ItemAvgStats<Electricity> :
  ItemStats<Electricity> : ItemStats`.
- **The subclass's only code — VERIFIED-FROM-ASSEMBLY**:
  `ValueToRaw(Electricity v) => (long)v.Value`;
  `RawToValue(long) => new Electricity((int)value)`;
  `FormatValue(long)` formats via
  `ElectricityQuantityFormatter.Instance.FormatNumberAndUnitOnly(new
  QuantityLarge(value))`. Ctor: `(Option<StatsManager> manager, bool
  isMonthlyEvent = false)`; `ElectricityManager` constructs all of
  its instances with the default, so electricity stats are NOT
  monthly events.
- **Units / scaling — VERIFIED-FROM-ASSEMBLY**: **the raw long IS
  kW, unscaled.** `Mafi.Electricity` is a struct over a single
  `public readonly int Value`; `OneKw => new Electricity(1)`,
  `FromMw(int) => Value = mw * 1000`, `Quantity => new
  Quantity(Value)`. No FRACTION_RANGE, no fixed-point. Any kW→MW
  presentation scaling happens in the formatter only (INFERRED: the
  formatter picks the display unit from the `QuantityLarge`
  magnitude; the stored/feed values are never rescaled).
- **`ItemStats` field layout — VERIFIED-FROM-ASSEMBLY** (all values
  are raw `long` in the type's unit, here kW):
  - scalars: `CurrentValue`, `ThisYearValue`, `LifetimeValue`
    (all protected, private set), `YearCollectionStarted` (int,
    internal), `FirstYearValue` (long, protected), `IsMonthlyEvent`
    (bool), private `Option<StatsManager> m_manager`;
  - four history rings, all `protected RleSequence`:
    `LastNDaysData` (cap 120), `LastNMonthsData` (cap 120),
    `LastNYearsData` (cap 100), `QuarterCenturiesData` (25-year
    buckets). Consts on the class: `QUARTER_CENTURY = 25`,
    `MAX_YEARS_OF_ANNUAL_DATA = 100`, `MAX_MONTHS_OF_MONTHLY_DATA =
    120`, `MAX_DAYS_OF_DAILY_DATA = 120`.
- **`RleSequence` packing — VERIFIED-FROM-ASSEMBLY**: struct over a
  private `Option<ulong[]>` ring (initial capacity 8 entries). Each
  entry packs the value in the low 55 bits (mask
  `0x7FFFFFFFFFFFFF`; bit `0x40000000000000` acts as the sign bit and
  is sign-extended on read) and a repeat count in bits 55+, max 512
  reps per entry (`MAX_REPS_PER_ENTRY`). Enumeration walks
  newest → oldest (INFERRED from the enumerator starting at the
  newest index; consistent with the UI chart being
  `rightToLeft: true`).
- **Avg semantics — VERIFIED-FROM-ASSEMBLY**: `ItemAvgStats<T>.Set(T)`
  calls `UpdateCurrentValue(raw, raw, raw)` — for an Avg stats
  object the three scalars `CurrentValue` / `ThisYearValue` /
  `LifetimeValue` ALL collapse to the most recent sample; the
  history is the real payload. Rollups on period boundaries
  (driven by `StatsManager`, which subscribes to `ICalendar`
  `NewDayEnd` / `NewMonthEnd` / `NewYearEnd` and fans out to every
  registered stats object): `OnNewDay` pushes `CurrentValue` into
  the daily ring and zeroes it; the monthly entry is
  `AggregateDaysToLastMonth() = LastNDaysData.GetAvgOfLastNValues(30)`
  (integer average); the yearly entry is
  `AggregateMonthsToLastYear() = GetAvgOfLastNValues(12)`; the
  25-year entry is `AggregateYears(25) =
  GetMaxOfLastNValues(25)` — a MAX, not an average.
- **Who feeds it — VERIFIED-FROM-ASSEMBLY**: `ElectricityManager`
  (public readonly fields `ProductionStats`, `ConsumptionStats`,
  `GenerationCapacityStats`, all `ElectricityAvgStats`) calls, from
  its sim-loop `updateStart`, `ProductionStats.Set(GeneratedThisTick)`,
  `ConsumptionStats.Set(ConsumedThisTick)`,
  `GenerationCapacityStats.Set(GenerationCapacityThisTick)` — i.e.
  each tick the PREVIOUS tick's aggregates become the new sample.
  Per-proto wrappers (`ElectricityManager.ProductionPerProto` /
  `ConsumptionPerProto` structs: public readonly proto +
  `ElectricityAvgStats` + `LastTick` + `EntitiesTotal`) are fed the
  same way (`Set(lastTickData.ProduceAndWasted)` /
  `Set(lastTickData.Consumed)`). `AddToCurrent` exists on
  `ItemAvgStats<T>` but the manager never calls it on these
  (VERIFIED-FROM-ASSEMBLY for the manager's call sites).
  Sampling consequence (INFERRED): a daily ring entry is the last
  tick sample taken before the day boundary, NOT a time-average
  over the day — the "Avg" averaging only appears at the
  day→month and month→year rollups. This is the single most
  important thing the live cross-check must confirm or refute.
- **Public read surface for a future route — VERIFIED-FROM-ASSEMBLY**:
  the rings and `CurrentValue` are protected, so a bridge route can
  only use what `ItemStats` / `ItemStats<T>` expose publicly:
  `GetLatestData(StatsDataRange, Lyst<long>)` (ring entries only;
  does NOT append the current partial period),
  `GetRangeTotal(StatsDataRange)`, `GetLastNDays / GetLastNMonths /
  GetLastNYears(int, Lyst<Electricity>)`, typed props `LastDay`,
  `LastMonth`, `LastYear`, `ThisYear`, `Lifetime` (the last two are
  near-useless for Avg stats per the Set semantics above),
  `HasAnyData` / `HasAnyNonZeroData`. `StatsDataRange` enum:
  `Last120Days, Last12Months, Last120Months, Last100Years,
  Last1000Years, QuarterCenturies`. (The internal
  `ItemStatsRawData` export struct — `long[] Daily/Monthly/Yearly/
  QuarterCenturies` + the scalars — is internal, not route-usable
  without reflection.)
- **How the game UI consumes it — VERIFIED-FROM-ASSEMBLY**:
  `Mafi.Unity.Ui.Statistics.ElectricityStatisticsTab.Overview`
  wraps the manager's three global stats directly in
  `ItemStatsDataSeriesAdapter` (series names: MaxCapacity /
  "+ Production" / "− Consumption") on a `LineChart` with an
  energy formatter; the adapter's `RefreshData(range)` fills its
  series from `GetLatestData(range, …)` with the raw longs
  unmodified. The Overview's range selector exposes only
  `Last120Days`, `Last12Months`, `Last1000Years` (updater default
  `Last120Months`). The breakdown / focus views use the per-proto
  stats objects through the same adapter, but sort and group by
  the per-proto `LastTick` values (this-tick, not the stats).
- **Live cross-check list for a future `/coi/v1/power` extension**:
  (1) bridge-read `GetLatestData` per range vs the Statistics
  window's Electricity tab chart at the same range, bar by bar;
  (2) newest-first ordering of the rings; (3) the daily-bar
  sampling question above (compare a daily bar against the
  this-tick `/power` values sampled across that day); (4) monthly
  bar == integer average of the last 30 daily bars; (5) per-proto
  series vs the tab's focus view for one proto.

### (b) Train activity / travel counters — no dedicated stats types exist; the counters are the shared ProductivityCounter family

- **Exact names — VERIFIED-FROM-ASSEMBLY**: there are NO standalone
  types named `*ActivityStats*` or `*TravelStats*` anywhere in
  `Mafi.Core.dll` / `Mafi.Base.dll` / `Mafi.dll`. What exists:
  - two PRIVATE nested enums in `Mafi.Core.Trains.Train`:
    `Train.TrainActivity { None, Working, Idle, Refueling,
    NotWorking }` and `Train.TrainTravelState { NotTravelling,
    FullSpeed, Accelerating, Braking, TrackSpeedLimit,
    BlockedByTrain }`;
  - public properties on `Train` (VERIFIED-FROM-ASSEMBLY):
    `ProductivityCounterHistory ActivityStats`,
    `ProductivityCounterHistory.Data ActivityStatsOngoingMonth`,
    `int ActivityStatsOngoingMonthTicks`, and the same trio as
    `TravelStats` / `TravelStatsOngoingMonth` /
    `TravelStatsOngoingMonthTicks` — all delegating to two private
    fields `ProductivityCounter m_activityCounter` /
    `m_travelCounter` (persisted in the train's `SerializeData`;
    counters only exist in saves ≥ version 337);
  - the counter types themselves are the SHARED machine
    productivity types in `Mafi.Core.Factory`:
    `ProductivityCounter` (struct), `ProductivityCounterHistory`
    (class), `ProductivityCounterHistory.Data` (struct),
    `ProductivityCounterLabels` / `ProductivityLabelCategory`.
- **`ProductivityCounter` — VERIFIED-FROM-ASSEMBLY**: fields are
  `public ProductivityCounterHistory HistoricData`, private
  `ProductivityCounterHistory.Data m_monthly`, private int
  `m_lastMonthCounter`. `ReportCategoryA/B/C/D()` increments that
  category in `m_monthly` and decrements `m_lastMonthCounter`;
  `ReportNoCategory()` ONLY decrements. When the counter hits 0,
  `saveMonthlyData()` resets it to **600**, pushes `m_monthly`
  into `HistoricData.ReportFullMonth(...)` and zeroes it. So one
  counter "month" bucket = **600 reports**, full stop. The ctor
  takes `initialTickCounter` (= the train's `TrainId.Value` at
  construction) and seeds `m_lastMonthCounter = (byte)(value % 100
  - 1)` (INFERRED: a phase stagger so trains do not all roll
  their first bucket over on the same tick).
  `OngoingMonthTicks`: if`HistoricData.Version != 0` it returns
  `600 - m_lastMonthCounter` (ALL reports this bucket, including
  NoCategory); if `Version == 0` it returns `m_monthly.Total`
  (categorised reports only) — a first-bucket quirk a decoder
  must reproduce or flag.
- **`ProductivityCounterHistory.Data` — VERIFIED-FROM-ASSEMBLY**:
  explicit-layout struct, size 8: four `ushort` fields
  `CategoryA` @0, `CategoryB` @2, `CategoryC` @4, `CategoryD` @6,
  unioned with a single `ulong RawData` @0 (equality/hash are on
  `RawData`). `Total => A + B + C + D`. Counts are report counts
  (per bucket ≤ 600 per category sum), NOT percentages; shares
  are derived at display time.
  `GetProductive(labels) = Σ category × label.IsProductiveMult`.
- **`ProductivityCounterHistory` — VERIFIED-FROM-ASSEMBLY**: consts
  `MONTHLY_RECORDS_COUNT = 12`, `YEARLY_RECORDS_COUNT = 12`,
  `TOTAL_RECORDS_TICK_COUNT = 43200`. Fields: `Data[12]
  m_monthlyRecordsBuffer` (ring; public `MonthlyRecordsBuffer` +
  `MonthlyRecordsBufferIndex`), `Data m_yearlyRolling`, `Data[12]
  m_yearlyRecordsBuffer` (ring + index), `Data
  m_totalRollingHalf`, int `Version` (= number of completed
  buckets; `FullMonthlyRecordsCount = clamp(Version − 1, 0, 12)`,
  `YearlyRecordsCount = min(Version / 12, 12)`).
  `ReportFullMonth` writes the next ring slot and adjusts
  `m_yearlyRolling` by the delta against the evicted slot; when
  the ring wraps (index 0) it calls `reportYearly`, which
  maintains `m_totalRollingHalf` by adding/subtracting
  `category >>> 1` — the stored total is HALVED (INFERRED: ratios
  over it are unaffected since numerator and denominator halve
  together, but an absolute-count decoder must double it).
  `CreateAverageOf(IIndexable<ProductivityCounterHistory>)`
  builds a cross-train average history (per-slot integer averages,
  skipping `RawData == 0` slots) — VERIFIED-FROM-ASSEMBLY it is
  consumed by `Mafi.Unity.Ui.Trains.TrainGroupingStatsCache`
  (INFERRED: the line/grouping panels' average view).
- **Reporting path — VERIFIED-FROM-ASSEMBLY**: `Train.reportStats(
  movedLessThanPlanned, coastingToSpeedLimit)` is called at the
  end of the spawned movement update and from
  `SimUpdateNotSpawned` (via `reportStatsNotSpawned`), i.e.
  (INFERRED) once per sim tick per train. It classifies the
  train's current state twice and reports exactly one category
  (or NoCategory) into each counter:
  - Activity mapping: Working→A, Idle→B, Refueling→C,
    NotWorking→D, None→NoCategory. `classifyActivity()` rules:
    paused / player-driving / `StateForUi.Unknown` → None;
    `NoValidGoals`, `NoPower`, `CannotFindPath`, `SelfIntersect`
    (plus two further error states) → NotWorking; a network
    train with no job → Idle, or Refueling if on a refuel
    schedule; not spawned → Idle; `ArrivalConditionsNotMet`,
    `AllStationsSkipped`, `AtOnlyStationOnLine` → Idle;
    `LoadingOrUnloading` → station activity: Working unless
    `StationInactiveDuration ≥ STATION_INACTIVE_DURATION_FOR_IDLE_STATS`
    (= 1 second, static ctor) → Idle; otherwise Working.
  - Travel mapping: FullSpeed→A, Accelerating→B, Braking→B
    (merged), TrackSpeedLimit→C, BlockedByTrain→D,
    NotTravelling→NoCategory. `classifyTravel()` only engages
    when spawned, unpaused, not player-driven, not at a station,
    and `StateForUi ∈ {Driving, WaitingForFreeTrack,
    WaitingForSuperBlock, WaitingForBidirectionalSuperBlock,
    DrivingToDepot}`; otherwise NotTravelling. Then, in order:
    BlockedByTrain if (`ClearanceThrottle < 100%` OR
    movedLessThanPlanned) AND `LastBlockingTrainIdOrNone` is set
    and ≠ own id; NotTravelling if speed is zero; TrackSpeedLimit
    if `SpeedLimit < MaxSpeed`, `SpeedLimit ≤ TargetSpeed`, and
    speed ≥ limit − tolerance OR coasting to the limit;
    FullSpeed if speed ≥ `MaxSpeed` − tolerance; Braking if
    `TargetSpeed < MaxSpeed` OR braking force > 0 OR accel force
    ≤ 0; Accelerating if not power-limited (`IsPowerLimited`
    uses `TRAVEL_STATS_SETTLED_EFFORT_SHARE` = 5%);
    fallback FullSpeed. Tolerance const:
    `TRAVEL_STATS_SPEED_TOLERANCE` = 0.01 tiles.
- **Labels — VERIFIED-FROM-ASSEMBLY** (Train static ctor,
  `Train.ACTIVITY_STATS_LABELS` / `TRAVEL_STATS_LABELS`):
  activity A = Working (`EntityStatus__Working`, productive),
  B = Idle, C = Refueling (`TrucksStats__RefuelingSelf`),
  D = **CannotWork** (`EntityStatus__CannotWork` — the UI label,
  not the enum name NotWorking), NoCategory = Paused.
  Travel A = FullSpeed (productive), B =
  AcceleratingAndBraking (productive), C = TrackSpeedLimit
  (productive), D = BlockedByTrains, NoCategory = NotTraveling.
- **How the in-game panel consumes it — VERIFIED-FROM-ASSEMBLY**:
  `Mafi.Unity.Ui.Inspectors.TrainInspector` adds two
  `ProductivityCounterUi` panels wired `ConnectTo(() =>
  Train.ActivityStats, () => Train.ActivityStatsOngoingMonth,
  () => Train.ActivityStatsOngoingMonthTicks, () =>
  Train.ACTIVITY_STATS_LABELS)` and identically for travel
  (panel titles `TrainTravelStats__Monthly` / `__Yearly`).
  `ProductivityCounterUi` builds its monthly chart as
  `ChartData(13 points, maxY = 600)` — 12 completed buckets plus
  the ongoing one; the NoCategory series is computed as
  `max(0, totalTicks − Data.Total)`; the headline percentages
  are `Percent.FromRatio(GetProductive(YearlyRolling),
  YearlyRolling.Total)` ("last 12 months") and the same over
  `TotalRollingHalf` ("last 12 years"). So the panel's headline
  share denominator is the CATEGORISED total, while its chart
  denominator is the 600-report bucket — a future decode must
  state which denominator it is using.
- **Live cross-check list for a future `/coi/v1/trains` decode**:
  (1) ongoing-month `Data` + `OngoingMonthTicks` vs the
  inspector's "Now" bar for one train, including the NoCategory
  remainder (600-bucket vs categorised-total denominators);
  (2) activity productive % == Working / Total and travel
  productive % == (A+B+C) / Total against the panel headlines;
  (3) monthly ring order — `MonthlyRecordsBufferIndex` is the
  NEWEST slot, the chart reads backwards from it; (4) the
  `Version == 0` first-bucket `OngoingMonthTicks` quirk on a
  freshly built train; (5) blocked share == travel category D
  for a train observed queueing behind another; (6) the
  grouping average (`CreateAverageOf`) vs a line panel, if the
  route ever serves line-level shares.

### (c) Custom-priority definitions — NOT enumerable from ProtosDb: no *Priority*Proto exists; the ids are per-class hardcoded strings

- **Verdict — VERIFIED-FROM-ASSEMBLY**: the hoped-for proto does
  NOT exist. `SetCustomPriorityCmd.PriorityId` is a plain
  `public readonly string` (same for `SetGlobalPriorityCmd`), and
  a reflection scan of `Mafi.Core.dll` + `Mafi.Base.dll` +
  `Mafi.dll` found **zero** types with "Priority" in the name
  deriving from any `Proto` base, and zero `*Proto` types with
  "Prio" anywhere in the full name. There is therefore no proto
  class to name, no id field to read, and nothing to enumerate —
  the `ProtosDb` enumeration surface itself is real but has no
  target here: `ProtosDb` offers `All<T>()`, `All(Type)`,
  `Filter<T>(Func<T,bool>)`, `Get<T>(ID)`, `GetOrThrow<T>(ID)`
  (all VERIFIED-FROM-ASSEMBLY). Hypothetical, for completeness
  only: had a `*Priority*Proto` existed, instances would have
  been `protosDb.All<T>()` with the id at `Proto.Id.Value` —
  that pattern is how every other catalogue in this file works,
  but it does not apply here.
- **Where the ids actually live — VERIFIED-FROM-ASSEMBLY**: the
  complete implementer set of `IEntityWithCustomPriority`
  (reflection scan, non-interface types assignable to the
  interface) is exactly six classes, and each hardcodes its own
  id strings in its `GetCustomPriority` / `SetCustomPriority` /
  `IsCustomPriorityVisible` if-chains:
  - `Mafi.Core.Buildings.Storages.Storage`: consts
    `IMPORT_PRIO_ID = "ImportPrio"`, `EXPORT_PRIO_ID =
    "ExportPrio"`;
  - `Mafi.Core.Buildings.Storages.NuclearWaste.NuclearWasteStorage`:
    inherits `Storage`, no override — same two ids;
  - `Mafi.Core.Buildings.Cargo.Modules.CargoDepotModule`:
    string LITERALS `"ImportPrio"` / `"ExportPrio"` (no consts);
  - `Mafi.Core.Buildings.Cargo.CargoDepot`: string LITERALS
    `"FuelImportPrio"` / `"FuelExportPrio"` (no consts);
  - `Mafi.Core.Buildings.Cargo.TradeDock`: const
    `CARGO_EXPORT_PRIO_ID = "CargoExportPrio"`;
  - `Mafi.Core.Buildings.Shipyard.Shipyard`: consts
    `FUEL_IMPORT_PRIO_ID = "FuelImportPrio"`,
    `FUEL_EXPORT_PRIO_ID = "FuelExportPrio"`,
    `CARGO_EXPORT_PRIO_ID = "CargoExportPrio"`,
    `SHIP_REPAIR_IMPORT_PRIO_ID = "ShipRepairImportPrio"`,
    `WORLD_CARGO_IMPORT_PRIO_ID = "WorldCargoImportPrio"`.
  The full distinct per-entity id universe is therefore **7
  strings**: `ImportPrio`, `ExportPrio`, `FuelImportPrio`,
  `FuelExportPrio`, `CargoExportPrio`, `ShipRepairImportPrio`,
  `WorldCargoImportPrio`. (A scan of every string const field
  containing "Prio" in all three assemblies found nothing else;
  the only other hits were `Mafi.Base` tutorial asset paths and
  terrain-editor strings, unrelated.)
- **The global pair is separate — VERIFIED-FROM-ASSEMBLY**:
  `Mafi.Core.Entities.Priorities.GlobalPrioritiesManager` holds
  consts `CONSTRUCTION_PRIORITY_ID = "ConstructionPriority"` and
  `DECONSTRUCTION_PRIORITY_ID = "DeconstructionPriority"` (both
  priorities default 7) and processes `SetGlobalPriorityCmd`
  itself; an unknown global id returns a command error
  ("Priority category … not found"), it does NOT assert. These
  are global values, not per-entity custom priorities, and are
  not part of the 7-id universe above.
- **Assert behaviour, pinned down — VERIFIED-FROM-ASSEMBLY**: in
  all five direct implementers (`Storage`, `CargoDepotModule`,
  `CargoDepot`, `TradeDock`, `Shipyard`), BOTH `GetCustomPriority`
  and `SetCustomPriority` end their if-chains with
  `Assert.Fail("Unknown custom priority: " + id)`. But
  `IsCustomPriorityVisible(string)` NEVER asserts — every
  implementation returns `false` for an unknown id (verified in
  all five; `NuclearWasteStorage` inherits `Storage`'s). The
  game's own UI follows the same discipline:
  `Mafi.Unity.Ui.Library.Inspectors.CustomPriorityToggleForBuffer`
  receives its two id strings as constructor parameters from each
  per-building inspector (per-class knowledge again, no central
  registry) and only calls `GetCustomPriority` for ids it was
  handed.
- **Safe decode strategy for a future route (INFERRED from the
  above)**: enumeration is a compile-time table keyed by concrete
  entity type — the 7-id universe above, exactly as v0.6.1
  already hardcoded `Storage`'s pair — and any id not in the
  entity's own row can be probed safely ONLY through
  `IsCustomPriorityVisible(id)` (false = not applicable), never
  through `GetCustomPriority`. No runtime discovery from
  `ProtosDb` is possible; if a future game update adds an
  implementer or an id, only a fresh assembly recon like this
  one will see it.

## v0.6.3 implementation (2026-11-03) — power averages + custom-priorities route

Built from recon round 4 (a) and (c) above. Read-only, Guard-wrapped,
staged as `dist/CoiBridge-mod-0.6.3.zip` (no upload, no live-game
contact — same standing window as v0.6.2).

### Power averages — wired, decoding UNVERIFIED

- `/coi/v1/power` (BridgeRoutesV6.Power) now appends, after the
  pre-existing this-tick fields:
  `"averages":{"production":{"lastDayKw":N,"lastMonthKw":N,"lastYearKw":N},
  "consumption":{...same...},"generationCapacity":{...same...}}`
  plus the sibling flag `"averagesUnverified":true`.
- Sources: the three public readonly `ElectricityAvgStats` fields on
  the already-injected `ElectricityManager` — `ProductionStats`,
  `ConsumptionStats`, `GenerationCapacityStats` — read through the
  typed props `LastDay` / `LastMonth` / `LastYear` on
  `ItemStats<Electricity>`, each returning `Electricity` whose
  `.Value` is exact kW, unscaled (recon round 4 (a)).
- Status: **UNVERIFIED.** The decoding follows the recon-round-4
  layout (monthly scalar = rollup average of daily samples; daily =
  last-tick sample before the day boundary, NOT a time-average),
  taken from offline assembly recon alone. No live cross-check has
  been possible; the recon round 4 (a) live cross-check list still
  applies in full (chart bar-by-bar comparison, newest-first
  ordering, daily-sampling question, monthly == avg of last 30
  daily, per-proto focus view). The `averagesUnverified` flag stays
  in the payload until that check passes.

### Custom priorities route — visibility-gate discipline

- New route `GET /coi/v1/priorities` in `BridgeRoutesV6`, which
  gains `IEntitiesManager` (`Mafi.Core.Entities`) as its 7th
  constructor parameter. Registered in `BridgeRoutes.s_routeTable`.
- Walk: every entity in `IEntitiesManager.Entities`, skipping
  `IsDestroyed`; entities implementing `IEntityWithCustomPriority`
  (`Mafi.Core.Entities.Priorities`) are probed over the 7-id
  universe from recon round 4 (c): `ImportPrio`, `ExportPrio`,
  `FuelImportPrio`, `FuelExportPrio`, `CargoExportPrio`,
  `ShipRepairImportPrio`, `WorldCargoImportPrio`.
- **Visibility-gate discipline (the safety core of this route):**
  each id is probed ONLY through `IsCustomPriorityVisible(id)` —
  it never asserts and returns false for an inapplicable id.
  `GetCustomPriority(id)` is called ONLY for an id that returned
  visible=true — the game's own UI discipline. `GetCustomPriority`
  / `SetCustomPriority` are NEVER called with an unprobed id (both
  `Assert.Fail` on unknown ids in every direct implementer), and
  `SetCustomPriority` is never called at all (read-only bridge).
- Exact fields emitted:
  `{"ids":["ImportPrio","ExportPrio","FuelImportPrio","FuelExportPrio","CargoExportPrio","ShipRepairImportPrio","WorldCargoImportPrio"],
  "entities":[{"id":<entity id int>,"proto":"<proto id>","priorities":{"<visible id>":<int>, ...}}, ...]}`
  — only entities with ≥1 visible id are included, and only the
  visible ids appear in each entity's `priorities` object.

### Version discipline

- `BridgeRoutes.ModVersion` and `manifest.json` version both
  `0.6.3`; readme header + "What's new in v0.6.3" section + routes
  list updated to match.

## Recon round 5 (2026-11-04) — per-instance machines + train counter accessors, CoiBridge v0.6.4

Surfaces verified with the reflection harness + ilspycmd BEFORE
coding (same discipline as round 3):

- `TrainsManager` carries `[GlobalDependency(RegistrationMode
  .AsEverything)]` — constructor-injectable like the other managers.
  `Trains` is `IIndexable<Train>`; `TrainDepots` also exists.
- `Train`: `Name` (string), `TrainId` (struct, `Value` is ushort),
  `TrainLine` (`Option<TrainLine>`), `IsPaused`, `IsSpawned`,
  `TrainCarsCount`, and the counter trios from recon round 4 (b) —
  `ActivityStats` / `ActivityStatsOngoingMonth` /
  `ActivityStatsOngoingMonthTicks`, same for `TravelStats`.
- `ProductivityCounterHistory` PUBLIC surface (the route uses only
  these): `Version`, `FullMonthlyRecordsCount`,
  `YearlyRecordsCount`, `MonthlyRecordsBuffer` +
  `MonthlyRecordsBufferIndex`, `YearlyRecordsBuffer` +
  `YearlyRecordsBufferIndex`, `YearlyRolling`, `TotalRollingHalf`.
  `Data`: public ushort fields `CategoryA–D`, public ulong
  `RawData`, `Total` property. The monthly buffer enumerates in
  STORED order; the recon says the index points at the newest slot —
  the route does not reorder (interpretation is the consumer's,
  post-cross-check).
- `Entity` base class: `IsPaused`, `IsEnabled`, `CanBePaused` are
  public on EVERY entity (machines included) — no interface cast
  needed for the machines route. `Machine.CurrentState` +
  `RecipesAssigned` were already used by the census.
- v0.6.4 placement decisions: `/coi/v1/machines` rows are built
  inside BridgeRoutes' shared scan (per-row try/catch +
  `skippedRows` counter) because the scan already walks every
  machine; the train counters were appended to the existing
  `/coi/v1/trains` handler behind a nested try/catch (`trainsError`
  fallback) so the lines payload can never be taken down by the
  counters block. Both choices bend the "new family = new class"
  rule deliberately — they extend existing routes/scans rather
  than adding a family. The payload flags the counters
  `"unverifiedDecoding": true`; the recon-round-4 (b) cross-check
  list is still the gate for any interpretation.

## Recon round 6 (2026-11-05) — vehicle recovery/cargo + train overload (full trails: qol-recon/06-vehicle-recovery.md, qol-recon/07-train-overload.md)

- **Vehicle recovery preserves cargo, always.** `RecoverVehicleCmd{vehicleId}` -> `Vehicle.TryRequestRecovery()` (rejects scrap/replacement-bound; idempotent while recovering; cancels ALL jobs + stops driving BEFORE enqueue — a failed enqueue still disrupts) -> `IVehiclesManager.TryEnqueueRecoveryJob`: `CanRecoverVehicle` (public: depot `CanAccept` exists AND `IUpointsManager.CanConsume(VEHICLE_RECOVERY_COST)`) -> closest depot -> `TryConsume(UpointsCategories.VehicleRecovery, 0.2)` -> `RecoverVehicleJob` (1 s wait, despawn in place, `SpawnJob` respawn at depot, drives out; `VehicleRecoveryManager.OnVehicleSpawned` restores assignment + config snapshot). NOTHING in the chain reads/writes `Truck.m_cargoBuffer` — load exits byte-identical. `VehiclesManager.VEHICLE_RECOVERY_COST` is `public static readonly Upoints` = 0.2, flat any vehicle. No refund on cancel (and abort drops the assignment snapshot).
- **`CanRecoverVehicle` consults cargo/stuck/jobs NOT AT ALL** — a policy mod adds detection (`Truck.IsCannotDeliverNotificationActive`; `PathFindingEntity.IsStuck / NavigationFailed / NavigationFailedStreak / IsFailingToNavigateRepeatedly`) and must pre-check the gate itself before scheduling.
- **StoreBuffer truth (corrects round-3 shorthand):** there is NO abstract global pool and NO `ProductsManager.StoreProduct`. `AssetTransactionManager.StoreBuffer/ClearAndStoreProduct/StoreProduct`: `CanBeDiscarded` -> `ProductsManager.ProductCleared` (stats-only destruction, `DestroyReason.Cleared`); else deposit into REGISTERED receiver buffers in global-priority order — every `Storage.StorageBuffer` self-registers via `AddGlobalInput/AddGlobalOutput(..., 10, entity)` — remainder to `m_overflowStorages.First` (shipyard), else destroyed. Mixed: members only to receivers already holding that member, remainder via `StoreBufferToOverflow` (`DestroyOnQuickRemove` -> destroyed; else first overflow). Stored product is ordinary stock in a real storage afterwards. NO StoreBuffer/StoreProduct overload takes a destination.
- **Truck buffer wall:** `Truck.CargoBuffer` is `internal`; `IVehicleForCargoJob` exposes no buffer. `IProductBuffer.TransferTo(target, ...)` is public and the target side is public (`StorageBase.Buffer` -> `Option<LogisticsBuffer>`), but a mod cannot obtain a truck's buffer — named-storage redirect is NOT buildable. Public doors: `Truck.TryDiscardCargo()` (gated on cannot-deliver notification; `VehicleCommandsProcessor.COST_TO_DISCARD_CARGO` public static = 0.1, `QuickRemove` category), `Truck.ClearCargoImmediately()` (ungated), `Truck.DestroyCargo(...)` (destruction). Research lead only: public `Truck.TakeCargo(...)` + target `StoreAsMuchAs(...)` composite — no shipped caller pairs them; stats accounting UNVERIFIED.
- **Replacement empties, recovery doesn't:** `Truck.TryRequestToGoToDepotForReplacement` runs `ClearCargoImmediately()` before driving to the depot (StoreBuffer semantics); the replacement spawns empty; cargo is never transferred vehicle-to-vehicle. Scrap path identical.
- **Train overload (0.8.8):** jobs are sized to fit at dispatch (`TrainNetwork.dispatchIdleTrains`: min(source avail, dest free cap, train cap)). On arrival the reservation makes arrival Allowed without a fullness check; fullness only throttles per-tick `SendAsMuchAsTo`; the train waits, force-departs still loaded after `IDLE_TIME_BEFORE_NETWORK_FORCE_DEPART = 5.Days()`, and `TrainNetworkJob.MoveToNextPhase()->Finalize(false)` completes the job with NO emptiness check (partial delivery + leftover aboard is vanilla). Leftover train = "lost train": `TrainNetwork.dispatchLostTrains` builds a delivery-only job (`Supply=None`) to the single destination with `Available >=` WHOLE quantity aboard, lowest per-product `NetworkPriority` (0-15, default 9) wins, ties by larger Available; none qualifies -> parked loaded at a waiting bay indefinitely.
- **No preferred-overflow seam anywhere (VERIFIED):** dispatcher choice is closed scoring (NetworkPriority, JobPenalty, passive thresholds, capacity). `TrainNetworkJob` fields are exactly {Network, Train, Supply, Demand, Product, LoadedSoFar, Quantity, State}. Station `ArrivalRules` (`TrainStationArrivalRule`: per-(station,product) fill thresholds + network threshold + priority + `LinesAlwaysAllow` + `RequireFullServiceOnArrival`) gate admissibility/passivity only. Manual `TrainStationScheduleItem`: multi-root pre-departure choice/balancing, `LoadOnly/UnloadOnly`, depart conditions, `SkipIfCannotArrive` — never a remainder divert. `TrainDepot` buffers are construction materials; it never unloads wagons; `RecoverTrainCmd` (cost = cars x 0.2) preserves cargo. Follow-up-job imitation would need internal/private plumbing (`Train.SetNetworkJob` internal, `getOrCreateJobLine` private) — out of pattern.
- IVehiclesManager surface (for mods): `Trucks/AllVehicles/Excavators/...` are `IReadOnlySet<T>`; `IsVehicleBeingRecovered(Vehicle)` is a MANAGER query (no entity property). `Upoints` has full arithmetic operators + `Format1Dec()`; `UpointsExtensions.Upoints()` exists for int/double/Fix32/Quantity.

## Recon round 7 (2026-11-05) — priority actuator surfaces (QoS round 5)

- **`Machine.State` is a nested enum** of `Mafi.Core.Factory.Machines.Machine`: { None, Broken, Paused, NotEnoughWorkers, NotEnoughPower, NotEnoughComputing, NotEnoughInput, InvalidPlacement, OutputFull, NoRecipes, Working }. `Machine.CurrentState` is a public property of that type; there is NO separate "disabled" state — disabled arrives via the entity-level `IsEnabled` flag. `Machine.Prototype` is `MachineProto` (public).
- **`GeneralPriorities` constants** (`Mafi.Core.Entities.Priorities.GeneralPriorities`, public static readonly ints): HIGHEST_PRIORITY=0, SUPER_HIGH=4, LOAN_PAYMENTS=5, VERY_HIGH=7, HIGH=8, DEFAULT=9, LOWEST_ACTIONABLE_PRIORITY=14, LOWEST_PRIORITY=15, IGNORE=16. Direction settled for good: **lower number = served sooner** (HIGH 8 < DEFAULT 9). Per-entity consumer values at 14 (cargo depot modules, shipyard/trade-dock exports, ruins export) corroborate "14 = deferrable background work".
- **`SetGeneralPriorityCmd` ctors** (ilspycmd): `SetGeneralPriorityCmd(IEntity entity, int priority)` and `SetGeneralPriorityCmd(EntityId entityId, int priority)`; fields `EntityId`/`Priority` are public readonly. A mod can construct it directly from the entity it just read — no id round-trip needed.
- **Machine implements `IEntityWithGeneralPriority`** (via LayoutEntity) and exposes `IsCargoAffectedByGeneralPriority` — a per-machine gate worth checking before scheduling: where false, the priority value is inert for the machine's cargo and a nudge would be a no-op.

## Recon round 8 (2026-11-05) — game clock + Upoints numeric decoding (QoS activity-feed round)

- **`ICalendar.CurrentDate` is the public clock.** Reflection dump of `Mafi.Core.Simulation.ICalendar` (impl: `Mafi.Core.Simulation.Calendar`): events `NewYear/NewYearEnd/NewMonthStart/NewMonth/NewMonthEnd/NewDay/NewDayEnd` (all `Mafi.IEvent`), plus `prop pub Mafi.GameDate CurrentDate`, `prop pub Mafi.Duration RealTime`, and Duration↔RelGameDate converters. **No tick anywhere on the interface** — a mod-side event can carry the in-game DATE but not the game tick; the tick remains a companion/API-side value only.
- **`Mafi.GameDate` is fully public**: Int32 props `Year`, `Month`, `Day` (+ `MonthName`, `FloorMonths`/`CeilMonths`, `RelGameDate`), public Int32 field `Value`, `ToString()`, `FormatLong()`, `Create(y,m,d)`. Formatted as `Year-Month-Day` it matches the API's date strings ("388-2-27").
- **`Upoints.Value` is a public `Mafi.Fix32` field**, and `Fix32.RawValue` is a public Int32 field — so a mod can record a plain numeric Upoints cost as `cost.Value.RawValue / 65536.0` (the same Fix32-raw/65536 decoding the bridge verified for CreditScore-style values). Used by QoSVehicleRecovery's activity records for the 0.2 recovery / 0.1 discard costs.

## Recon round 9 (2026-11-05) — placement/construction commands (full trail: qol-recon/09-placement.md)

- **`TileTransform.Position` IS the centre tile.** `LayoutEntityBase.SetTransform`: `base.CenterTile = transform.Position`; layout occupied tiles/ports are relative to it (`proto.Layout.GetOccupiedTilesRelative(transform)`). The bridge topology space and the placement space are the same space — Protocol A's H-A-pos-1 confirmed from code, footprint-origin hypothesis dead.
- **`Rotation90` faces**: Deg0=(dx 1, dy 0), Deg90=(0, 1), Deg180=(−1, 0), Deg270=(0, −1); the `(dx,dy)` ctor resolves by sign and `(0,0)` asserts. The web transform's `rotation:{dx,dy}` form is fully determined; the `rotFlip` arm is the packed `Transform90RotFlip` byte (packing unread — don't use).
- **`CreateStaticEntityCmd` execution** (`EntitiesCommandsProcessor.createStaticEntityFromCmd`): proto lookup as `IStaticEntityProto` (unknown id → result-error, result `EntityId.Invalid`) → `TryCheckUnlocked` (research gate) → factory instantiate → `EntitiesManager.TryAddEntity(New, allowValidationSuppression)` running the standard `LayoutEntityAddRequest` validator chain; on error the instance is destroyed and the error carries the validator message. Success result = the new `EntityId`. The class's `IsFree` field is `[Obsolete("isFree is ignored")]` — **no free placement exists**.
- **Placement = construction site, cost = delivery.** `StaticEntity.OnAddedToWorld` auto-starts construction (unless `DoNotStartConstructionAutomatically`): `ConstructionManager.StartConstruction` makes one empty `ProductBuffer` per cost product (capacity = cost) registered for truck delivery; **nothing is deducted at placement**. Planning mode starts sites paused.
- **`allowValidationSuppression` is proto-gated**: suppress flags exist only on protos implementing `IProtoWithValidationSuppressFlag` and come from the proto; a suppressed error adds the entity anyway and files it in the invalid-entities registry. For flagless protos the argument is a no-op.
- **`FinishBuildOfStaticEntityCmd`** is processed by `ConstructionManager` with `payWithUnity: true` hardcoded: in-construction → Unity quick build; in-deconstruction → Unity quick removal; finished non-upgradable entity → result-error "Failed to perform quick action." Web arg name is `id`, not `entityId`. The free `FinishBuildOfStaticEntityCheatCmd` exists in code but is **absent from the web registry**.
- **Deconstruction state machine** (`ConstructionManager.StartDeconstruction`): invalid state → instant destroy; untouched site (0 steps, empty buffers) → instant removal, no refund; site with deliveries → deconstruction progress hauling the delivered products back; finished building → buffers pre-filled with `GetSellValue(cost)` = cost × `DeconstructionRefundMultiplier` property (value unread), created as physical stock (`ProductCreated(Deconstruction)`) and hauled away — completion needs unpaused truck time. `StartDeconstructionOfStaticEntityCmd` first passes `CanRemoveEntity` remove-validators.
- **Transports are not placed by `CreateStaticEntityCmd`.** Creation is `BuildTransportCmd` {protoId, pivotPositions (non-empty), pillarHints, start/end Direction903d?, disablePortSnapping, allowDirectConnection} → `TransportsManager.TryBuildOrJoinTransport` (build-or-JOIN semantics; result can be a mini-zipper id). **`BuildTransportCmd` and `BatchCreateStaticEntitiesCmd` are both ABSENT from the web registry** — the unlisted-type channel question (Protocol B) now gates belts/pipes/blueprints too.
- **Listed transport modifiers**: `AddTransportPillarCmd` indexes `Trajectory.TilesSupportInfo` (NoAttachment/out-of-range errors; builds-or-extends; pillar under a constructed transport is force-constructed instantly); `RemoveTransportPillarCmd` only when `IsPillarRedundant`, instant destroy, no refund; `DeconstructTransportSegmentCmd` splits a sub-section into deconstruction, `quickRemove:true` adds the Unity quick-removal; **`ClearTransportCmd` only toggles cargo products-removal** (request/cancel) — it removes nothing structural; `ReverseTransportCmd` reverses the whole entity via `TryReverseTransport`.
- **Track**: `CreateTrainTrackEntityWithDirectionCmd : CreateStaticEntityCmd` — ctor asserts direction ≠ Unknown; override creates via `EntitiesCreator` then `NotifyDirectionChanged` on `IEntityWithTrainTrackFriend`. Ground/elevated proto auto-selected by terrain in the processor. `CreateNewTrainLineCmd`/`CreateNewTrainNetworkCmd` are parameterless, processed by `TrainLinesManager`/`TrainNetworksManager`, returning the new line/network id (empty objects).

## Recon round 10 (2026-11-05) — transports/blueprints + the web-channel verdict (full trail: qol-recon/10-transports-blueprints.md)

- **Q1 SETTLED FROM CODE: an unlisted type can NEVER be constructed from `POST /command`.** `WebCommandRoutes.command` does a pure dictionary lookup in a prebuilt `WebCommandIndex` (miss → HTTP 400 "Command type '\<name\>' is unknown or cannot be built from JSON yet."). The index is built once at server start from the assemblies of `resolver.AllResolvedInstances`; `WebCommandIndex.tryCreateInfo` keeps a type **only if ≥1 public ctor passes `JsonObjectBuilder.CanBuild`**. `JsonObjectBuilder.createBuildInfo` Blocks collections (`IEnumerable`/`IImmutableArray`/`Mafi.Collections…`), interfaces/abstract/arrays/System types, and — via the routes' predicate `(type) => !type.IsValueType && !typeof(IInputCommand).IsAssignableFrom(type)` — **any reference type that is not itself a command**. `[Obsolete]`/`[OnlyForSaveCompatibility]` ctors are rejected in `canBuildParamsOf`. No reflection fallback exists. Protocol B is retired on this evidence.
- **Why each target is absent:** `BuildTransportCmd` — both ctors take `ImmutableArray<Tile3i>`/`ImmutableArray<Tile2i>` (collections → Blocked; second ctor also `[Obsolete]`). `BatchCreateStaticEntitiesCmd` — ctor takes `ImmutableArray<EntityConfigData>` (collection → Blocked). `ToggleEdictEnabledCmd` — its only ctor takes the **live `EdictProto` object** (non-command reference type → excluded); no argument-key spelling could ever have worked — the Protocol B key ladder was testing the wrong layer.
- **`BuildTransportCmd`** (`InputCommand<EntityId>`, processor `TransportsCommandsProcessor`): {protoId, pivotPositions `ImmutableArray<Tile3i>` (non-empty enforced; absolute tiles, Z=height — start, corners, end), pillarHints `ImmutableArray<Tile2i>`, start/end `Direction903d?`, disablePortSnapping, allowDirectConnection=false; isFree ignored}. No product field — proto is the only selection. Processor: proto lookup → `TryCheckUnlocked` → `TransportsManager.TryBuildOrJoinTransport` (build-or-JOIN); result = new transport id, else the start/end mini-zipper id, else success with `EntityId.Invalid`. UI ground truth (`TransportBuildController`): `new BuildTransportCmd(proto.Id, result.RequestPivots, result.SupportedTiles.Map(x => x.Xy), result.RequestStartDirection, result.RequestEndDirection, m_disableSnapping)`.
- **`BatchCreateStaticEntitiesCmd`** (`InputCommand`, bool result; processor `EntitiesCommandsProcessor`): {configData `ImmutableArray<EntityConfigData>`, buildMiniZippers=DeferToProto, allowValidationSuppression=false, applyConfiguration=false; isFree ignored}. **Per-item, NOT atomic** — failures recorded (last error wins), successes stay; transports route to `TryBuildTransportFromConfig`, statics to the recon-09 validator chain, tracks to the track builder, trees to planting. Identity shortcut makes re-apply idempotent for buildings. **Result is bool + last-error only — no ids returned** (recover via census diff). No size limit in code.
- **`EntityConfigData` IS the blueprint item**: a property bag over five typed dicts (ints/bools/strings/string-arrays/byte-arrays) — the exact serialization our codec decodes; `Transform`/`Trajectory`/`Pillars`/`OriginalEntityId` are dict-backed accessors. Stored trajectory blob = startDir RelTile3i, endDir RelTile3i, pivotCount, Tile3i pivots (`TrajectorySerializer`); on read it is **rebuilt from pivots** via `TransportTrajectory.TryCreateFromPivots(..., ignoreSoftConstraints: true)` — pivots authoritative, directions are end-port hints.
- **The game's blueprint flow**: `Blueprint.Items` is `ImmutableArray<EntityConfigData>` (same deserialization as our strings). `StaticEntityMassPlacer` (Unity) applies `ApplyTransformDelta(Δpos, Δrot, Δreflect, pivot=old origin)` via previews; transports get `Trajectory.OffsetBy(offset)` + pillars offset by `offset.Xy`; `OriginalEntityId` cleared on copies; `IsAutoBuiltByParent` protos skipped. Confirm schedules **ONE** `BatchCreateStaticEntitiesCmd(items, DeferToProto, allowValidationSuppression: false, applyConfiguration: true)` for normal placement.
- **Codec gaps** (detail in recon 10): no payload gap for placement (a mod can deserialize via the game's own path — but `Blueprint.DeserializeForBlueprints`/`EntityConfigData.DeserializeForBlueprints` are `internal`; public-access route is the build round's open probe, with a per-item `CreateStaticEntityCmd`+`BuildTransportCmd` job format as fallback). Real gap: rotating a stored blueprint's transports = new pivot/direction rotation math (game does it in Unity previews). Trajectory-direction worry downgraded: pivots rule.
- **Mod channel is the only route** for transports/blueprints/edicts: all three ctors are public with mod-assemblable values. Design note (recon 10 §Q5, NOT built, needs Philip's posture decision): QoSBuilder mod executing single-use, expiring, gameId-pinned job files the companion writes ONLY at the §12 confirm step; results via the QoSEventLog feed into the Log tab; partial-placement honesty via census/topology diff.

## Recon round 11 (2026-11-05) — SAVE SERIALIZATION: calendar events serialize their subscribers; the eligibility rule + the sanctioned hand-written pattern (QoS save-bug fix, suite 0.5.1)

Full incident trail: qos/BUILD-NOTES.md round 7. The durable rules,
all decompiled from the 0.8.8 assemblies (Mafi.dll / Mafi.Core.dll):

- **`ICalendar` events are SAVED events.** `calendar.NewDayEnd.Add(this, handler)`
  looks identical to shipped code because it IS the shipped call shape
  (`StatsManager` does exactly `calendar.NewDayEnd.Add(this, new Action(onNewDay))`).
  What differs is the SUBSCRIBER's serializability: `EventBase<T>.Add`
  stores `CallbackSaveData { Owner, DeclaringType, MethodName }` and
  `EventBase.SerializeData` writes that list into every save;
  `CallbackSaveData.Serialize` calls `writer.WriteGeneric(value.Owner)`.
  **Subscribing any object to a saveable event makes that object part of
  the save format.** `m_callbacksSaveData` is the field to check; the
  live delegate list (`m_callbacks`) is [DoNotSave].
- **Eligibility rule (quoted mechanics).** `BlobWriter.WriteGeneric(object)` ->
  special factories -> `GenericSerializersFactory.CreateClassSerializer`:
  structs use StructSerializer; concrete CLASSES use `DirectCallSerializer<T>`,
  whose constructor requires `SerializerGenerator.TryGetSerializeMethod(type, out _)`
  == `type.GetMethod("Serialize", BindingFlags 24 /* Public|Static */)` to find
  `public static void Serialize(T, BlobWriter)` AND the matching
  `public static T Deserialize(BlobReader)`. Missing -> factory returns null ->
  save dies with "Failed to create generic serializer for '<Class>'".
  `BlobWriter.CanSerialize(type)` is exactly that probe, and
  `DependencyResolver.serializeData` uses it to EXCLUDE unserializable
  resolved instances from the save's resolver section — which is why an
  unserializable global dep is harmless UNTIL something saved (like an
  event) references it directly.
- **`[ManuallyWrittenSerialization]` (Mafi.Serialization) is the sanctioned
  hand-written route.** The serializer-spec generation/validation pass
  (SerializerGenerator.generateSerializationSpecs) skips marked types, and
  THROWS for a type that has Serialize/Deserialize methods but is marked
  neither `[GenerateSerializer]` nor `[ManuallyWrittenSerialization]`.
  So: hand-written pair WITHOUT the attribute = load-time failure; pair
  WITH the attribute = the designed path for types the generator cannot
  handle (mod types with runtime-only state are exactly that).
- **The pair's shape** (copied from generated code on
  `Mafi.Core.Simulation.StatsManager`): Serialize =
  `if (writer.TryStartClassSerialization(value)) writer.EnqueueDataSerialization(value, s_delayed)`;
  Deserialize = `if (reader.TryStartClassDeserialization<T>(out var o)) reader.EnqueueDataDeserialization(o, s_delayed); return o;`.
  SerializeData writes genuine persistent state only; global-dependency
  REFERENCES are written as `writer.WriteGeneric(field)` and restored by
  `reader.SetField(this, "field", reader.ReadGenericAs<ICalendar>())`;
  dependency FIELDS are restored by
  `reader.RegisterResolvedMember(this, "field", typeof(DepType), isField: true)`,
  resolved from the game's DependencyResolver at FinalizeLoading
  (resolution failure = CorruptedSaveException — register only types the
  resolver provably holds: game global deps, and the mod instance itself,
  which the resolver already constructor-injects).
- **Load identity.** The blob object map materialises each class instance
  ONCE (uninitialised — no ctor, no field initialisers); the event's lazy
  `Callbacks` getter rebinds saved CallbackSaveData via
  `Delegate.CreateDelegate(actionType, data.Owner, method)` against that
  instance. Therefore DeserializeData must restore EVERYTHING the callback
  path touches, including re-initialising session-only collections
  (documented "resets on reload" semantics make that free).
- **Do NOT store a bare `ModJsonConfig` in a serializable service.**
  ModJsonConfig is not resolver-registered, so it cannot be a
  RegisterResolvedMember target. Hold the mod instance (`m_mod`) instead
  and read `m_mod.JsonConfig` at use time.
- **The genuinely unsaved callback surface is `IGameLoopEvents`**
  (GameLoopEvents' lists are [DoNotSave]/[DoNotSaveCreateNewOnLoad]) —
  renderer-init / new-game lifecycle only, no periodic hook. ICalendar has
  NO non-saveable surface (all 7 members are saveable IEvents).
- **Removal-safety consequence.** Any mod whose global-dep service
  subscribes to a saveable event leaves a serialized footprint in saves;
  its manifest must set `can_remove_from_saved_game: false` (the game
  then blocks removal with a clear message instead of producing an
  unloadable save). "Registers no prototypes" no longer implies
  removal-safe — check event subscriptions too.
- Applied: QoSChickens / QoSVehicleRecovery / QoSPriorityActuator 0.1.2,
  suite pack 0.5.1 (qos/BUILD-NOTES.md round 7). Audit: QoSCore,
  QoSWorldMap, CoiBridge all clear (no saveable-event subscriptions;
  evidence in the same round). Code-level verification only — final
  proof is a live save + reload on the fixed build.

## Recon round 12 (2026-11-05) — QoSBuilder probe: the blueprint deserialization path IS public (QoSBuilder build round)

- **Probe question** (recon 10's open flag): `Blueprint.DeserializeForBlueprints` / `EntityConfigData.DeserializeForBlueprints` are `internal` (BlobReader-based) — can a mod reach blueprint-string → `EntityConfigData[]` at all? **Verdict: YES, via a fully public facade. No reflection, no internals.** Probe harness: `qos/build/probe/` (reflection survey + attribute reads + targeted ilspycmd).
- **Internals are closed to mods**: `InternalsVisibleTo` on Mafi.Core/Mafi.Base/Mafi grants only Mafi's own assemblies (Mafi.Unity, Mafi.Base, Mafi.Tests, …) — no mod-facing grant. The internal `Blueprint` class (vis=internal) and its BlobReader deserializers stay unreachable at compile time. They don't need to be reached:
- **THE FACADE — `Mafi.Core.Entities.Blueprints.BlueprintsLibrary`**: public class carrying `[GlobalDependency]` (as is `ConfigSerializationContext`), so a mod service constructor-injects the game's own library instance. **`TryParseFromString(string code, out string error, out IBlueprintItem result)` is public** (4 overloads; the instance ones use the library's own `m_serializationContext`) and is a pure parse — it calls `tryParseFromStringCore` directly and does NOT add anything to the player's library (contrast `TryAddBlueprintFromString(folder, code, out item)`, which does). This is the sanctioned string → blueprint path.
- **`IBlueprint` is public and carries the payload**: `Items` is a public `ImmutableArray<EntityConfigData>` property on the interface — exactly the type `BatchCreateStaticEntitiesCmd`'s public ctor consumes. `EntityConfigData` is public, with **public setters** for `Transform` / `Trajectory` / `Pillars` / `OriginalEntityId`, a public `CreateCopy()`, and a public `Prototype` field. The placer's skip rule is public too: `BlueprintRotationUtils.ShouldSkipForPlacement(config)`.
- **Transform math is all public**: `TileTransform` (public struct; public `Position`/`Rotation`/`IsReflected` fields; ctor `(Tile3i, Rotation90, bool)`; `OffsetBy(RelTile3i)` offsets position only, `RotateBy(Rotation90)` composes rotation only). Blueprint strings store positions **blueprint-local** (origin = capture origin — codec doc), so world placement = rotate local coords about the origin, then add the anchor: statics via `Tile3i.RotatedAroundZ(Rotation90)` (public) + `Rotation90` composition; transports by rebuilding the trajectory from transformed pivots via the **public static** `TransportTrajectory.TryCreateFromPivots(proto, pivots, startDir, endDir, out traj, out err, ignoreSoftConstraints, allowDenormalizedStartEndDirections, padStart)` — the same call the game's own trajectory read path uses (pivots authoritative, directions hints). Pillars are absolute XYs, offset/rotated with the same delta.
- **gameId surface settled**: the vanilla `/api/v1/game-info` handler (`GameInfoApi`, decompiled) constructor-injects **`Mafi.Logging.IGameIdProvider`** and serves `GameId.ToString()` ("gameId stays the same for a playthrough"). A mod service injecting `IGameIdProvider` therefore reads exactly the value the companion pins from game-info — the job-file gameId check compares like with like.
- **Command state**: `InputCommand<TResult>` exposes public `IsProcessed` / `Result` / `HasError` / `ErrorMessage`; `IInputScheduler.ScheduleInputCmd<T>(T) -> T`. (QoSBuilder still reports only claimed/scheduled/refused — the batch result is bool + last-error and per-item detail does not exist; the honest placement verdict stays the companion's census diff, per recon 10.)
- **Fallback remains fully public** (not needed for v1): `CreateStaticEntityCmd(StaticEntityProto.ID, TileTransform, bool)` and `BuildTransportCmd(StaticEntityProto.ID, ImmutableArray<Tile3i>, ImmutableArray<Tile2i>, Direction903d?, Direction903d?, bool, bool)` ctors are public; `Direction903d` has a public `(dx, dy, dz)` ctor and `Proto.ID` a public `(string)` ctor.
- **Save-safety note for the builder's own service**: its job scan runs on `ICalendar.NewDayEnd` — a SAVED event (round 11) — so the service carries the same `[ManuallyWrittenSerialization]` pair as the fixed feature services (only the calendar reference is written; every other dependency re-resolves via `RegisterResolvedMember`, including the consumed-job-id record path state — no: the processed-ids record is a FILE next to the jobs folder, never serialized state).

## Recon round 13 (2026-11-06) — terrain heights, on-map deposits, designations (CoiBridge v0.6.5; full trail: qol-recon/11-terrain-deposits.md)

- **TerrainManager is the terrain surface**: `[GlobalDependency(AsSelf)]`, inject concrete. `TerrainWidth/Height`, `HeightsData` (ReadOnlyArray<HeightTilesF>), `GetHeight(Tile2i|Tile2iIndex)`, layer access via `GetLayerAt(index, i)` for `i < GetLayersCountNoBedrock(index)+1` (walks overflow chains; bottom layer = `Bedrock` proto), `ResolveSlimMaterial(slimId)`, `IsOcean(Tile2i)`, limits via `MinOnLimits`/`MaxOnLimitsExcl`.
- **Index math (decompiled)**: `GetTileIndex(x, y) = y * TerrainWidth + x` — row-major over every per-tile array.
- **Height semantics**: `HeightTilesF.Value` is Fix32 (65536 = 1.0) in TILE units. `TerrainTile` constants: TILE_SIZE_M=2, TILE_AREA_M=4, **TILE_VOLUME_M=8** — a tile is 2 m × 2 m, one height unit is 2 m, one tile³ is 8 m³. Yields are the game's own: `TerrainMaterialProto.MinedQuantityPerTileCubed` + `ThicknessToQuantity(thickness) -> PartialQuantity`.
- **Coordinate space = entity space, proven from code**: `TerrainTile.WithHeightFloored` decompiles to `TileCoordSlim.ExtendHeight(Height.TilesHeightFloored)` — Tile3i.Z IS floor(terrain height in tiles). Entity positions the bridge already serves (LayoutEntity.CenterTile, Transport.StartPosition, TileTransform.Position) are Tile3i over the same Tile2i grid. No transform exists between terrain (x, y) and entity (x, y).
- **On-map deposits are terrain material layers — there is no deposit object.** Per tile: up to 4 slim layers + overflow chain (`TileMaterialLayers`); a layer is `TerrainMaterialThicknessSlim {SlimId, Thickness(ThicknessTilesF)}` and `ToPartialProductQuantity(manager)` returns the game's exact per-tile mined quantity {Product, Quantity(PartialQuantity/Fix32)}. Mining removes layer thickness, so remaining quantity = today's layer sum — depletion-exact, no counter needed (none exists). `ITerrainResource`/`MapTerrainResourceStats` are map-GEN only.
- **Designations are readable**: `ITerrainDesignationsManager.Designations`; kind partition via `ITerrainMiningManager.MiningDesignations` / `ITerrainDumpingManager.DumpingDesignations` (residue = "other", e.g. forestry). All three managers `[GlobalDependency(AsEverything)]` → inject interfaces. `TerrainDesignation`: Area (RectangleTerrainArea2i), OriginTileCoord, SizeTiles, Min/MaxTargetHeight (HeightTilesI), IsFulfilled, NumberOfJobsAssigned, ProtoId. Read-only enumeration ONLY — their events stay unsubscribed (round 11).
- **Query params (first parameterised bridge routes)**: shipped `ProductsApi` handlers bind `WebRouteRequest request` as first param, the rest from the query string BY NAME with C# defaults. Region route follows that shape exactly.
- **Payload discipline**: full height grid is ~2–4 MB JSON at 640×640 → `/terrain` = meta + full-grid min/max + point-sampled stride grid (≤96×96); exact heights via `/terrain/region`, capped at 16,384 tiles. Heights travel as raw Fix32 ints.

## Recon round 14 (2026-11-06) — terrain designations ARE schedulable commands (Behaviour Distillation round)

- **Web inventory is empty, and that is not the verdict.** `live/commands.json` (240 commands) contains zero designation/terrain commands — the same JsonObjectBuilder collection block from round 10 (`ImmutableArray<…>` ctor params are Blocked), not an absence in the game.
- **The shipped commands exist in `Mafi.Core.Terrain.Designation`** (0.8.8 assemblies): `AddTerrainDesignationsCmd(Proto.ID protoId, ImmutableArray<DesignationData> data)` : `InputCommand<ImmutableArray<Tile2i>>` (result = origins placed); `RemoveDesignationsCmd(ImmutableArray<Tile2i> origins)` : same result type; `QuickFulfillDesignationsCmd(RectangleTerrainArea2i area, Option<ProductProto> product)` — **EXCLUDED BY POSTURE** (instant/Unity fulfil bypasses the economy; never use, never reconsider quietly).
- **`TerrainDesignationsManager` is the processor** (`ICommandProcessor<…>` + `IAction<…>` for all three). Add's Invoke: proto lookup (unknown proto → error result) → per-item `AddOrReplaceDesignation(proto, data)` → result = all origins. **Modify = Add at the same origin (replace semantics). Delete = Remove by origins.** No separate modify command exists or is needed.
- **`DesignationData`** (readonly struct): `OriginTile` (Tile2i) + four corner `HeightTilesI` targets (Origin, PlusX, PlusXY, PlusY) + `CenterTargetHeight` (HeightTilesF). [LoadCtor] parameter order: originTile, originTarget, plusXTarget, plusXYTarget, plusYTarget, centerTarget. This is exactly the payload the earthworks estimator / snapping procedure v2 produces (origin + 4 corner heights; centre derivable).
- **Protos** (`TerrainDesignationsData.RegisterData`): `IdsCore.TerrainDesignators.MiningDesignator / DumpingDesignator / LevelDesignator / ForestryDesignator` (bridge readback labels: "MiningDesignation"/"DumpingDesignation"). Mining: preferInitialBelowTerrain=false, no-tower warning on; Dumping: preferInitialBelowTerrain=true; Leveling: both fulfilment fns present; Forestry: isTerraforming=false.
- **The QoS scheduler route carries them.** `IInputScheduler.ScheduleInputCmd<T>(T) -> T` is the proven QoS/QoSBuilder channel and does NOT need JSON-buildability — the ctor shape matters only for assembling the value mod-side, and every value here is mod-assemblable (Proto.ID from string, ImmutableArray from a List, DesignationData public ctor).
- **In-the-wild precedent (shipping mods, same channel):** Auto Forestry Designations commits its whole plan as ONE `ScheduleInputCmd(new AddTerrainDesignationsCmd(s_forestryProto.Id, designations.ToImmutableArray()))` and waits on `command.IsProcessed` (afd `src/AFD.Scan.cs:CommitDesignationsCoroutine`); ATD submits its entire mining body the same way and verifies every origin by read-back before registering it (atd `src/ATD.Scan.cs:CreateDesignationsCoroutine`).
- **VERDICT: designations are EXECUTABLE-BY-AGENT** via a QoSBuilder job-type extension (or sibling QoS executor) — single-use, expiring, gameId-pinned, sha256-sealed job files written by the companion only at a §12-style confirm step; commit as ONE batch; verdict by `/designations` read-back (proto + data equality per origin). **NOT reachable via the web §12 channel today.** Executor NOT built in this round (Philip's build decision); until built + sandbox-proven, designation behaviours in BEHAVIOURS.md are plan-producing/advisory. Per-action-class authorisation applies once built.

## Recon round 15 (2026-11-06) — bridge v0.6.6: /designations serves corners + centre (designation design note, flagged decision 1)

- **The runtime object retains everything.** `TerrainDesignation.Data` (public property, shipped `Mafi.Core.dll`) returns the full `DesignationData` — the route never needed new sensing, only new emission. Corners read as `Data.OriginTargetHeight.Value` etc. (`HeightTilesI.Value` is the int); centre as `Data.CenterTargetHeight.Value.RawValue` (`HeightTilesF.Value` is `Fix32`).
- **Route change (additive only):** each `/coi/v1/designations` row now also carries `corners:[origin, plusX, plusXY, plusY]` — **ctor order** (PlusXY before PlusY, per round 14) — and `centerRaw` (raw Fix32, 65536 = 1 tile). All pre-existing fields byte-identical in name/shape. Verdict consequence: read-back can now check full `DesignationData` equality for sloped cells, not just the min/max band.
- **Open question 4 settled code-side:** `TerrainDesignation.ProtoId => Prototype.Id`, and `TerrainDesignationsData.RegisterData` (Mafi.Core) registers the protos with `IdsCore.TerrainDesignators.*` — const strings `"MiningDesignator" / "DumpingDesignator" / "LevelDesignator" / "ForestryDesignator"`. The route therefore emits `proto: "MiningDesignator"`; the v065 synthetic's `"MiningDesignation"` matches the protos' *display* names ("Mining designation"), not their ids. Round 14's parenthetical "(bridge readback labels: "MiningDesignation"/…)" is **corrected by this round**: the labels are the partition-derived `kind` values ("mining"/"dumping"/"other"); the `proto` field carries the Designator strings. Still code-derived — a live 0.6.5/0.6.6 capture is the final proof.
- **Synthetic debt recorded:** `live-synthetic-v065/bridge-designations.json` predates this change and already disagreed with the route (merged areas, proto string) — stage 4 regenerates it before its checks mean anything (SPEC Addendum XXI).
- Build 0/0; package `dist/CoiBridge-mod-0.6.6.zip` 27,399 B, sha256 `806b7a9e33559ce15e8f53728b33a73a98a69e184af7b1d3094aac92ebcffe10`; 0.6.5 zip re-verified untouched (`3f26d817…38cf5`). Live verification joins the weekend checklist.

## Recon round 16 (2026-11-13) — vehicle assignment surfaces (dynamic-fleet design round; full design: dev/DYNAMIC-FLEET-DESIGN.md)

All findings ilspycmd against the shipped 0.8.8 refs (Mafi.Core.dll) unless marked.

- **The four commands** (`Mafi.Core.Vehicles.Commands`, processed by `VehicleCommandsProcessor`):
  - `AssignVehicleToEntityCmd(EntityId vehicleId, EntityId entityId)` — concrete vehicle -> `IEntityAssignedWithVehicles` target. Processor does NOT check `CanVehicleBeAssigned` (the type path does); it calls `entity.AssignVehicle(vehicle)` directly.
  - `AssignVehicleTypeToEntityCmd(DynamicEntityProto.ID vehicleId, EntityId entityId, int count, LogisticsZoneId? zoneId)` — `vehicleId` is a PROTO id string (e.g. "TruckT2"), `MAX_COUNT = 100`. Processor: proto lookup -> target lookup -> `CanVehicleBeAssigned(proto)` gate -> zoneMask = target's own `ZoneMask` unless `zoneId` given (then that zone's `Mask`) -> loops `entity.AssignVehicle(vehiclesManager, proto, zoneMask)` count times. Partial fulfilment is SILENT: the command reports success even if fewer (or zero) vehicles were free.
  - `UnassignVehicleCmd(EntityId vehicleId)` — if `vehicle.AssignedTo.HasValue`, `vehicle.UnassignFrom(owner)`; success either way (idempotent).
  - `UnassignVehicleFromEntityCmd(protoId, entityId, count, LogisticsZoneId? zoneToAssign)` — loops `entity.UnassignVehicle(proto)` count times. QUIRK (UNVERIFIED intent): when `zoneToAssign.HasValue`, the processor calls `option.Value.SetLogisticsZone(Option<LogisticsZone>.None)` — as decompiled it CLEARS the freed vehicle's zone rather than assigning the named one. Automation rule until live-tested: always send `zoneToAssign: null`.
- **Type-assign never steals.** `AssignedVehiclesExtensions.AssignVehicle(entity, IVehiclesManager, proto, zoneMask)` = `vehiclesManager.GetFreeVehicle<Vehicle>(proto, entity.Position2f, zoneMask)` then assign if found. `GetFreeVehicle` candidates: proto match AND `Vehicle.CanBeAssigned` AND `(vehicle.ZoneMask & zoneMask) != 0`; winner = min squared distance to the entity position, with +10,000,000 penalty if disabled and +1,000,000 if a Truck that is not empty. `Vehicle.CanBeAssigned` = `AssignedTo.IsNone && !IsOnWayToDepotForScrap && !IsOnWayToDepotForReplacement` — free pool only, by construction.
- **Type-unassign picks the game's vehicle, not yours.** `AssignedVehiclesExtensions.UnassignVehicle(entity, proto)` removes `Enumerable.LastOrDefault(entity.AllVehicles.Where(proto match))` — which concrete vehicle leaves is list-order dependent (UNVERIFIED which; treat as game-chosen).
- **Concrete assign = steal + double job cancel.** `Vehicle.OnAssignTo(owner, doNotCancelJobs)`: if already assigned, `Assert.Fail` then `UnassignFrom(oldOwner)` first; then (unless doNotCancelJobs) `Jobs.CancelAll()`; sets `AssignedTo`. The command path uses the defaults, so a concrete reassign cancels the vehicle's current jobs — its in-progress haul is abandoned mid-route.
- **Unassign cancels jobs, keeps cargo.** `Vehicle.UnassignFrom(owner, cancelJobs = true)`: `Jobs.CancelAll()` -> zone reset to first zone matching the OLD owner's zone mask -> `owner.UnassignVehicle(this, cancelJobs)` -> `AssignedTo = None`. `Truck.UnassignFrom` override adds only job-provider/layout cleanup — NOTHING in the unassign chain touches the truck's cargo buffer (contrast: replacement/scrap run `ClearCargoImmediately()`). A freed loaded truck keeps its load and re-enters general logistics with it.
- **Assignment is exclusive and total.** `Vehicle.NeedsJob`: an assigned vehicle NEVER takes general logistics jobs (`AssignedTo.HasValue` -> false); an unassigned one takes jobs iff it has no true job. Every truck on a tower is a truck removed from construction/general haulage — the dispatcher's real currency. `Vehicle.AssignedTo` is `Option<IEntityAssignedWithVehicles>`, public getter, and IS serialized in saves (vehicle SerializeData writes it) — assignments made via these vanilla input commands are ordinary game state, exactly what the tower UI itself produces; no QoS-style serializer exposure.
- **MineTower** (`Mafi.Core.Buildings.Mine.MineTower : LayoutEntity, IEntityAssignedWithVehicles`): two typed pools `AssignedVehicles<Excavator, ExcavatorProto>` / `AssignedVehicles<Truck, TruckProto>`; public sensing: `AssignedExcavatorsTotal`, `AllAssignedExcavators`, `AssignedTrucksTotal`, `AllVehicles`, `Area` (PolygonTerrainArea2i), `ZoneMask`, `AssignedInputStorages / AssignedOutputStorages` (+ towers/ore-sorters variants), `AssignedFuelStations`, `AllowNonAssignedOutput`. `CanVehicleBeAssigned(proto)`: any ExcavatorProto -> true; TruckProto -> true iff its ProductType is loose (or unset) — tanker trucks can NEVER be tower-assigned.
- **Competition set**: `TreeHarvester` (a Vehicle that is itself `IEntityAssignedWithVehicles`) and `FuelStation` also implement the interface — towers, harvesters and fuel stations all draw on the one free pool.
- **Excavator sensing is public and rich** (`Mafi.Core.Vehicles.Excavators.Excavator`): `State: ExcavatorState { Idle, DoJob, WaitingForTruck, LoadTruck, WaitingForShovel, GettingUnstuck }` + `StateChangedOnSimStep` (dwell is computable) + sustained `IsIdle`; `MineTower` back-reference; `Cargo`/`TotalCargoQuantity`/`IsFull`/`RemainingCapacity`/`Prototype.Capacity`; `IEntityWithProductivityCounter` (monthly + historic). `WaitingForTruck` is the canonical truck-starvation signal.
- **Truck/vehicle sensing**: `Truck.Cargo` (ProductQuantity), `TotalCargoQuantity`, `IsEmpty/IsFull`, `Capacity`; `Vehicle.HasTrueJob` (public, used by vanilla `HasUsefulIdleVehicle`), `Vehicle.NeedsRefueling` / `IsFuelTankEmpty` (public fuel-tank summaries; the tank itself is private). Vanilla's own idle definition exists: `AssignedVehiclesExtensions.HasUsefulIdleVehicle(entity)` = any assigned vehicle `IsEnabled && !IsDestroyed && !HasTrueJob`.
- **Managers**: `IVehiclesManager` exposes `IReadOnlySet<T>` collections (`Trucks / AllVehicles / Excavators / ...`); already consumed by QoSVehicleRecovery, so it is resolvable from mod context. `MineTowersManager` exists; per-tower enumeration can equally walk `IEntitiesManager` for `MineTower` (the bridge's existing pattern).

## Recon round 17 (2026-11-13) — fleet route member shapes (CoiBridge v0.6.7, dynamic-fleet stage (a))

Reflection dumps (bridge/recon harness) against the shipped 0.8.8 refs, settling the member-level shapes round 16 left open for the `/coi/v1/fleet` route:

- **Sim-step source — RESOLVED.** `Mafi.Core.Simulation.ISimLoopEvents` (interface) exposes `CurrentStep: Mafi.SimStep`, `IsSimPaused`, `SimSpeedMult`; the concrete `SimLoopEvents` exists in Mafi.Core. `Mafi.SimStep` is a struct with a public `int Value` field and `STEPS_PER_SECOND = 10` (10 steps = 1 game second). The fleet route injects the interface in its ctor (same pattern as the terrain managers) and emits `simStep` + per-excavator `stateAgeSteps = CurrentStep.Value - StateChangedOnSimStep.Value`. DI resolvability of the interface is asserted by the pattern, not yet by a live load — first live capture is the proof (if resolution fails, only the fleet class is lost; it resolves in its own try/catch).
- **`Excavator.StateChangedOnSimStep: Mafi.SimStep`** (public) — dwell is `CurrentStep - StateChangedOnSimStep` in steps; divide by 10 for game seconds.
- **`Vehicle.HasTrueJob`** is a public bool declared on `Vehicle` itself (alongside `JobsCount: int`, `HasJobs: bool`); the current job TYPE name remains UNVERIFIED (jobs live behind the non-public `Jobs` sequence) — the route ships `hasTrueJob` + `jobsCount` only, per the design's v1 fallback.
- **Vehicle position**: `DynamicGroundEntity` (base of every vehicle) exposes `GroundPositionTile2i: Tile2i`, `Position2f/3f`, and `IsSpawned: bool` — the route emits the integer ground tile.
- **`MineTower.Area: PolygonTerrainArea2i`** — the struct carries `BoundingBoxMin/BoundingBoxMax: Tile2i` (public fields) and `Polygon: Mafi.Numerics.Polygon2i`, whose public field `Vertices` is an `ImmutableArray<Vector2i>` (Vector2i has public X/Y). The route emits vertices + bbox; `ContainsTile(Tile2i)` also exists if a bridge-side containment join is ever wanted (attribution stays companion-side per the design).
- **`ProductQuantity`** is a struct with public FIELDS `Product: ProductProto` (null when empty) and `Quantity: Quantity` (`.Value` int) — used for `Truck.Cargo`, `Excavator.Cargo`.
- **`Excavator.OngoingMonthlyData`** is the shared `ProductivityCounterHistory.Data` struct (CategoryA–D + RawData + Total) whose decoding is UNVERIFIED (recon round 4 (b) discipline) — the fleet route OMITS excavator productivity entirely in v1 rather than serve raw counters under a decoded name.
- **Excavator bucket capacity** has no direct proto property (the round-16 note's `Prototype.Capacity` does not exist as such on ExcavatorProto); the route derives `bucketCapacity = Cargo.Quantity + RemainingCapacity` from two verified instance members (empty: remaining = full bucket; full: cargo = full bucket).
- **`IEntityAssignedWithVehicles : IEntity`** — an assignment owner therefore has `.Id` directly; owner kind is by runtime type (`MineTower` / `TreeHarvester` / `FuelStation` / other). `TreeHarvester` is itself a `Vehicle` that owns vehicles.
- **`IVehiclesManager`** also exposes `VehiclesLimitLeft` / `MaxVehiclesLimit` (ints) — emitted in the pool summary.

## Recon round 18 (2026-11-13) — the vehicle job model IS public (CoiBridge v0.6.8, dynamic-fleet stage A.5)

Reflection dumps (bridge/recon harness) + targeted ilspycmd against the shipped 0.8.8 refs. This round OVERTURNS the round-16/17 fallback ("the current job's TYPE name is behind a non-public surface — ship hasTrueJob + jobsCount only"). That was true of the `Jobs` SEQUENCE; it is not true of the CURRENT job:

- **The current job is a public property.** `PathFindingEntity` (the abstract base of `Vehicle`, `Mafi.Core.Entities.Dynamic`) declares PUBLIC: `CurrentJob: Option<IVehicleJobReadOnly>`, `CurrentJobInfo: LocStrFormatted`, `JobsCount: int`, `HasJobs: bool`, `HasTrueJob: bool`. (On `Vehicle` itself the older `JobsOld` sequence prop is non-public, and `PathFindingEntity.Jobs` is non-public — the QUEUE beyond the current job stays unreadable: no queue positions, only the count.)
- **`IVehicleJobReadOnly`** (public interface) = `Id: VehicleJobId` + `JobInfo: LocStrFormatted`. `VehicleJobId` is a struct with a public `int Value` field — a stable per-job identity: a job CHANGE is detectable by id change even while `HasTrueJob` stays true.
- **`VehicleJob` base class** (public abstract) adds public `IsTrueJob`, `IsDestroyed`, `IsBeingCancelled`, `IsCancelled`, `HoldsResourceReservation`, `SkipNoMovementMonitoring`. There is NO creation/start-step member anywhere on the job (fields are only id, flags, cancel deadline, observers) — a job's start step is NOT readable; the companion infers it from its own poll transitions.
- **`LocStrFormatted.Value` is the finished string.** The struct is a readonly wrapper over a public `string Value` field (ctor takes the finished text; `ToString()` returns it). Decompiled `CargoDeliveryJob.JobInfo`: `Tr.VehicleJob__DeliveringTo.Format(CargoToDeliver.FormatNumberAndUnitOnly(), m_inputBuffer.Entity.Prototype.Strings.Name)` — i.e. JobInfo is the game's own UI sentence for the job ("Delivering 60 Iron ore to <entity name>"), eagerly formatted. Serving `JobInfo.Value` serves the game's words, not a decoding.
- **Structured cargo is public via the job interfaces**: `ICargoDeliveryJob.CargoToDeliver: ProductQuantity` and `ICargoPickUpJob.CargoToPickup: ProductQuantity` (both public interfaces extending IVehicleJob). The concrete job object behind `CurrentJob` can be cast to them at runtime; `GetType().Name` on the same object gives the job class (CargoDeliveryJob, CargoPickUpJob, MixedCargoDeliveryJob, MiningJob, DumpingJob, DriveToJob, NavigateToJob, ChainedNavigationJob, RefuelSelfJob, RefuelOtherVehicleJob, TreeHarvestingJob, TreeHarvesterLoadTruckJob, TreePlantingJob, SurfaceModificationJob, CleanExcavatorJob, GetUnstuckJob, RecoverVehicleJob, WaitingJob, EmptyJob, … — 26 concrete IVehicleJob impls listed by the harness).
- **Per-class extras that are public**: `MiningJob.TileToMine: TerrainTile?`; `DumpingJob.PrimaryDesignation: TerrainDesignation` (its `OriginTileCoord` is public, round 13) + `GoalName`; `CargoDeliveryJob`/`CargoPickUpJob.GoalName: LocStrFormatted`. NOT public: each job's internal State enum (e.g. `MiningJob+State` rides a non-public field; `StateChanged` is a non-public prop) — per-job PHASE is not served; and the cargo jobs' target BUFFER (`m_inputBuffer`/`m_outputBuffer` are private fields; the buffer-typed props are non-public explicit interface implementations), so the destination ENTITY ID is not publicly reachable — JobInfo's text names the destination by its prototype's display name, which is what the game itself shows.
- **Movement facts are public too** (`DrivingEntity`, base of PathFindingEntity): `IsMoving: bool`, `IsDriving: bool`, `LifetimeDistanceTraveled: Fix64` (`Fix64.RawValue: long` public; `IntegerPart` is the type's own whole-unit decoding). The fleet route serves isMoving verbatim and the raw lifetime counter — the companion uses raw DELTAS as a movement corroboration signal and never converts the unit (the driving model works in tiles, but the counter's unit is not asserted here).
- **Serving rule applied (case (a) of the A.5 brief)**: every field above is a public, compile-time member verified in this round — no reflection, no non-public access, no version-pinned internals. The route marks nothing as internal. Fail-closed behaviour: any exception while building a vehicle's job block omits the block (job fields null) and never fails the row.
