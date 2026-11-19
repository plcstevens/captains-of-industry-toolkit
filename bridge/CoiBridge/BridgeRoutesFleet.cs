using System;
using System.Collections.Generic;
using System.Text;
using Mafi;
using Mafi.Core;
using Mafi.Core.Buildings.FuelStations;
using Mafi.Core.Buildings.Mine;
using Mafi.Core.Entities;
using Mafi.Core.Entities.Dynamic;
using Mafi.Core.Simulation;
using Mafi.Core.Terrain;
using Mafi.Core.Vehicles;
using Mafi.Core.Vehicles.Excavators;
using Mafi.Core.Vehicles.Jobs;
using Mafi.Core.Vehicles.TreeHarvesters;
using Mafi.Core.Vehicles.TreePlanters;
using Mafi.Core.Vehicles.Trucks;
using Mafi.Core.WebApi;

namespace CoiBridge;

/// <summary>
/// v0.6.7 fleet-sensing route (job detail added in v0.6.8): the
/// vehicle-assignment state the dynamic-fleet dispatcher
/// (dev/DYNAMIC-FLEET-DESIGN.md) needs —
/// Mine Control Tower pools, excavator states with dwell, every
/// vehicle's assignment, and the free pool. One route,
/// /coi/v1/fleet, three sections (towers / vehicles / owners)
/// plus a pool summary.
///
/// Surfaces, all read from the shipped 0.8.8 assemblies
/// (recon rounds 16 + 17 in bridge/dev/MODDING-NOTES.md):
///   * MineTower (Mafi.Core.Buildings.Mine) — Area
///     (PolygonTerrainArea2i: Polygon.Vertices +
///     BoundingBoxMin/Max), ZoneMask, AssignedExcavatorsTotal /
///     AssignedTrucksTotal, AllAssignedExcavators,
///     AssignedOutputStorages / AssignedInputStorages (both
///     IEntity sets), AllowNonAssignedOutput. Towers are
///     enumerated by walking IEntitiesManager (the bridge's
///     existing pattern).
///   * Excavator — State (ExcavatorState), StateChangedOnSimStep
///     (Mafi.SimStep, .Value int), Cargo (ProductQuantity:
///     Product field may be null, Quantity.Value), IsFull,
///     IsIdle. The monthly productivity counter
///     (OngoingMonthlyData) is the shared ProductivityCounter
///     Data struct whose decoding is UNVERIFIED (round 4 (b)
///     discipline) — it is deliberately NOT served here.
///   * Vehicle (via IVehiclesManager.AllVehicles) — AssignedTo
///     (Option of IEntityAssignedWithVehicles, which is itself
///     an IEntity, so the owner id is direct), CanBeAssigned
///     (the free-pool predicate the type-assign command uses),
///     HasTrueJob + JobsCount, NeedsRefueling /
///     IsFuelTankEmpty (the only two fuel facts the game
///     exposes), IsEnabled / IsPaused / IsSpawned,
///     GroundPositionTile2i (DynamicGroundEntity).
///   * Current job (v0.6.8, recon round 18 — ALL public):
///     PathFindingEntity.CurrentJob is an
///     Option of IVehicleJobReadOnly (Id: VehicleJobId.Value,
///     JobInfo: LocStrFormatted whose .Value is the game's own
///     finished UI sentence for the job). The concrete object
///     gives its class name via GetType() and, for cargo jobs,
///     the public ICargoDeliveryJob.CargoToDeliver /
///     ICargoPickUpJob.CargoToPickup ProductQuantity;
///     DumpingJob.PrimaryDesignation.OriginTileCoord is public.
///     NOT served: the job QUEUE beyond the current job (the
///     Jobs sequence is non-public), any job's internal state
///     enum (non-public), a job start step (no such member
///     exists), and the destination entity ID (the cargo jobs'
///     buffer fields are private — JobInfo names the target).
///     IsMoving + LifetimeDistanceTraveled.RawValue
///     (DrivingEntity) ride along as movement facts; the raw
///     counter's unit is deliberately not decoded.
///   * Truck — Cargo, Capacity, IsEmpty.
///   * ISimLoopEvents (Mafi.Core.Simulation) — CurrentStep
///     (SimStep.Value) and IsSimPaused; SimStep.STEPS_PER_SECOND
///     = 10, so stateAgeSteps / 10 = dwell in game seconds.
///
/// This class is a SEPARATE global dependency, resolved in its
/// own try/catch in CoiBridgeMod.Initialize: if IVehiclesManager
/// or ISimLoopEvents cannot be injected, only /fleet is lost.
/// Same hard rules as every bridge route: read-only, no
/// subscriptions, no writes, Guard-wrapped. Uncached — the
/// vehicle walk is a few hundred rows and the companion polls
/// on its own slow cadence.
/// </summary>
[GlobalDependency(RegistrationMode.AsEverything)]
public sealed class BridgeRoutesFleet {

	private readonly IEntitiesManager m_entities;
	private readonly IVehiclesManager m_vehicles;
	private readonly ISimLoopEvents m_sim;

	public BridgeRoutesFleet(IEntitiesManager entities,
			IVehiclesManager vehicles, ISimLoopEvents sim) {
		m_entities = entities;
		m_vehicles = vehicles;
		m_sim = sim;
		Log.Info("CoiBridge: BridgeRoutesFleet constructed (entities/vehicles/sim injected)");
	}

	/// <summary>Fleet state: towers with pools + per-excavator
	/// rows, every vehicle with its assignment, the competing
	/// non-tower owners, and the free-pool summary.</summary>
	[WebRoute("/coi/v1/fleet", WebRouteStage.Background, "GET", "Fleet: mine-tower pools, excavator states with dwell, vehicle assignments, free pool.")]
	public WebRouteResponse Fleet() {
		return BridgeRoutes.Guard("/coi/v1/fleet", () => {
			int simStep = m_sim.CurrentStep.Value;

			var towers = new List<MineTower>();
			var owners = new List<string>();
			foreach (IEntity e in m_entities.Entities) {
				if (e.IsDestroyed) continue;
				if (e is MineTower tower) {
					towers.Add(tower);
				} else if (e is FuelStation fs) {
					owners.Add(OwnerRow(fs.Id.Value, fs.Prototype.Id.Value,
						"fuelStation", fs.AllVehicles.Count));
				}
			}

			var sb = new StringBuilder();
			sb.Append("{\"simStep\":").Append(simStep)
				.Append(",\"stepsPerSecond\":").Append(SimStep.STEPS_PER_SECOND)
				.Append(",\"simPaused\":").Append(m_sim.IsSimPaused ? "true" : "false")
				.Append(",\"towers\":[");
			bool first = true;
			foreach (MineTower t in towers) {
				if (!first) sb.Append(',');
				first = false;
				sb.Append(BuildTowerRow(t, simStep));
			}
			sb.Append("],\"vehicles\":[");
			var freeByProto = new Dictionary<string, int>();
			first = true;
			foreach (Vehicle v in m_vehicles.AllVehicles) {
				if (v.IsDestroyed) continue;
				if (!first) sb.Append(',');
				first = false;
				sb.Append(BuildVehicleRow(v, simStep));
				if (v.CanBeAssigned && (v is Truck || v is Excavator)) {
					string proto = v.Prototype.Id.Value;
					freeByProto[proto] = freeByProto.TryGetValue(proto, out int c) ? c + 1 : 1;
				}
				if (v is TreeHarvester harvester) {
					owners.Add(OwnerRow(harvester.Id.Value,
						harvester.Prototype.Id.Value, "harvester",
						harvester.AllVehicles.Count));
				}
			}
			sb.Append("],\"owners\":[");
			for (int i = 0; i < owners.Count; i++) {
				if (i > 0) sb.Append(',');
				sb.Append(owners[i]);
			}
			sb.Append("],\"pool\":{\"freeByProto\":{");
			first = true;
			foreach (KeyValuePair<string, int> kv in freeByProto) {
				if (!first) sb.Append(',');
				first = false;
				sb.Append('\"').Append(BridgeRoutes.JsonEscape(kv.Key))
					.Append("\":").Append(kv.Value);
			}
			sb.Append("},\"vehiclesLimitLeft\":").Append(m_vehicles.VehiclesLimitLeft)
				.Append(",\"maxVehiclesLimit\":").Append(m_vehicles.MaxVehiclesLimit)
				.Append("}}");
			return sb.ToString();
		});
	}

	private static string OwnerRow(int id, string proto, string kind, int vehiclesTotal) {
		return "{\"id\":" + id + ",\"proto\":\"" + BridgeRoutes.JsonEscape(proto) +
			"\",\"kind\":\"" + kind + "\",\"vehiclesTotal\":" + vehiclesTotal + "}";
	}

	private string BuildTowerRow(MineTower t, int simStep) {
		var sb = new StringBuilder();
		Tile3i ctr = t.CenterTile;
		sb.Append("{\"id\":").Append(t.Id.Value)
			.Append(",\"proto\":\"").Append(BridgeRoutes.JsonEscape(t.Prototype.Id.Value))
			.Append("\",\"pos\":[").Append(ctr.X).Append(',').Append(ctr.Y).Append(',').Append(ctr.Z)
			.Append("],\"zoneMask\":\"").Append(t.ZoneMask)
			.Append("\",\"area\":{\"vertices\":[");
		PolygonTerrainArea2i area = t.Area;
		var vertices = area.Polygon.Vertices;
		for (int i = 0; i < vertices.Length; i++) {
			if (i > 0) sb.Append(',');
			sb.Append('[').Append(vertices[i].X).Append(',').Append(vertices[i].Y).Append(']');
		}
		sb.Append("],\"bboxMin\":[").Append(area.BoundingBoxMin.X).Append(',').Append(area.BoundingBoxMin.Y)
			.Append("],\"bboxMax\":[").Append(area.BoundingBoxMax.X).Append(',').Append(area.BoundingBoxMax.Y)
			.Append("]},\"excavatorsTotal\":").Append(t.AssignedExcavatorsTotal)
			.Append(",\"trucksTotal\":").Append(t.AssignedTrucksTotal)
			.Append(",\"allowNonAssignedOutput\":").Append(t.AllowNonAssignedOutput ? "true" : "false")
			.Append(",\"assignedOutputs\":[");
		bool first = true;
		foreach (var o in t.AssignedOutputStorages) {
			if (!first) sb.Append(',');
			first = false;
			sb.Append(o.Id.Value);
		}
		sb.Append("],\"assignedInputs\":[");
		first = true;
		foreach (var inp in t.AssignedInputStorages) {
			if (!first) sb.Append(',');
			first = false;
			sb.Append(inp.Id.Value);
		}
		sb.Append("],\"excavators\":[");
		first = true;
		foreach (Excavator ex in t.AllAssignedExcavators) {
			if (!first) sb.Append(',');
			first = false;
			sb.Append(BuildExcavatorRow(ex, simStep));
		}
		sb.Append("]}");
		return sb.ToString();
	}

	private static string BuildExcavatorRow(Excavator ex, int simStep) {
		var sb = new StringBuilder();
		ProductQuantity cargo = ex.Cargo;
		sb.Append("{\"id\":").Append(ex.Id.Value)
			.Append(",\"proto\":\"").Append(BridgeRoutes.JsonEscape(ex.Prototype.Id.Value))
			.Append("\",\"state\":\"").Append(ex.State.ToString())
			.Append("\",\"stateChangedStep\":").Append(ex.StateChangedOnSimStep.Value)
			.Append(",\"stateAgeSteps\":").Append(Math.Max(0, simStep - ex.StateChangedOnSimStep.Value))
			.Append(",\"isIdle\":").Append(ex.IsIdle ? "true" : "false")
			.Append(",\"isFull\":").Append(ex.IsFull ? "true" : "false")
			.Append(",\"bucketCapacity\":").Append(cargo.Quantity.Value + ex.RemainingCapacity.Value)
			.Append(",\"cargoQty\":").Append(cargo.Quantity.Value)
			.Append(",\"cargoProduct\":");
		if (cargo.Product != null) {
			sb.Append('\"').Append(BridgeRoutes.JsonEscape(cargo.Product.Id.Value)).Append('\"');
		} else {
			sb.Append("null");
		}
		sb.Append('}');
		return sb.ToString();
	}

	/// <summary>The vehicle's current job as JSON, or "null".
	/// Every member read here is public (recon round 18). Any
	/// failure omits the block — a job must never take its
	/// vehicle's row (or the route) down with it.</summary>
	private static string BuildJobBlock(Vehicle v) {
		try {
			if (!v.CurrentJob.HasValue) return "null";
			IVehicleJobReadOnly job = v.CurrentJob.Value;
			var sb = new StringBuilder();
			sb.Append("{\"id\":").Append(job.Id.Value)
				.Append(",\"class\":\"").Append(BridgeRoutes.JsonEscape(job.GetType().Name)).Append('\"')
				.Append(",\"isTrue\":").Append(job is VehicleJob vj && vj.IsTrueJob ? "true" : "false");
			string info = job.JobInfo.Value;
			sb.Append(",\"info\":");
			if (string.IsNullOrEmpty(info)) {
				sb.Append("null");
			} else {
				sb.Append('\"').Append(BridgeRoutes.JsonEscape(info)).Append('\"');
			}
			ProductQuantity? cargo = null;
			if (job is ICargoDeliveryJob delivery) {
				cargo = delivery.CargoToDeliver;
			} else if (job is ICargoPickUpJob pickup) {
				cargo = pickup.CargoToPickup;
			}
			if (cargo.HasValue) {
				ProductQuantity pq = cargo.Value;
				sb.Append(",\"cargoProduct\":");
				if (pq.Product != null) {
					sb.Append('\"').Append(BridgeRoutes.JsonEscape(pq.Product.Id.Value)).Append('\"');
				} else {
					sb.Append("null");
				}
				sb.Append(",\"cargoQty\":").Append(pq.Quantity.Value);
			}
			if (job is DumpingJob dumping && dumping.PrimaryDesignation != null) {
				Tile2i origin = dumping.PrimaryDesignation.OriginTileCoord;
				sb.Append(",\"targetTile\":[").Append(origin.X).Append(',').Append(origin.Y).Append(']');
			}
			sb.Append('}');
			return sb.ToString();
		} catch (Exception) {
			return "null";
		}
	}

	private string BuildVehicleRow(Vehicle v, int simStep) {
		string kind = v is Truck ? "truck"
			: v is Excavator ? "excavator"
			: v is TreeHarvester ? "harvester"
			: v is TreePlanter ? "planter"
			: "other";
		var sb = new StringBuilder();
		Tile2i pos = v.GroundPositionTile2i;
		sb.Append("{\"id\":").Append(v.Id.Value)
			.Append(",\"proto\":\"").Append(BridgeRoutes.JsonEscape(v.Prototype.Id.Value))
			.Append("\",\"kind\":\"").Append(kind)
			.Append("\",\"pos\":[").Append(pos.X).Append(',').Append(pos.Y)
			.Append("],\"assignedTo\":");
		if (v.AssignedTo.HasValue) {
			IEntityAssignedWithVehicles owner = v.AssignedTo.Value;
			string ownerKind = owner is MineTower ? "tower"
				: owner is TreeHarvester ? "harvester"
				: owner is FuelStation ? "fuelStation"
				: "other";
			sb.Append(owner.Id.Value)
				.Append(",\"ownerKind\":\"").Append(ownerKind).Append('\"');
		} else {
			sb.Append("null,\"ownerKind\":null");
		}
		sb.Append(",\"canBeAssigned\":").Append(v.CanBeAssigned ? "true" : "false")
			.Append(",\"hasTrueJob\":").Append(v.HasTrueJob ? "true" : "false")
			.Append(",\"jobsCount\":").Append(v.JobsCount)
			.Append(",\"isMoving\":").Append(v.IsMoving ? "true" : "false")
			.Append(",\"lifetimeDistanceRaw\":").Append(v.LifetimeDistanceTraveled.RawValue)
			.Append(",\"job\":").Append(BuildJobBlock(v))
			.Append(",\"needsRefueling\":").Append(v.NeedsRefueling ? "true" : "false")
			.Append(",\"isFuelTankEmpty\":").Append(v.IsFuelTankEmpty ? "true" : "false")
			.Append(",\"isEnabled\":").Append(v.IsEnabled ? "true" : "false")
			.Append(",\"isPaused\":").Append(v.IsPaused ? "true" : "false")
			.Append(",\"isSpawned\":").Append(v.IsSpawned ? "true" : "false");
		if (v is Truck truck) {
			ProductQuantity cargo = truck.Cargo;
			sb.Append(",\"cargoQty\":").Append(cargo.Quantity.Value)
				.Append(",\"cargoProduct\":");
			if (cargo.Product != null) {
				sb.Append('\"').Append(BridgeRoutes.JsonEscape(cargo.Product.Id.Value)).Append('\"');
			} else {
				sb.Append("null");
			}
			sb.Append(",\"capacity\":").Append(truck.Capacity.Value)
				.Append(",\"isEmpty\":").Append(truck.IsEmpty ? "true" : "false");
		}
		if (v is Excavator ex) {
			sb.Append(",\"excavator\":").Append(BuildExcavatorRow(ex, simStep));
		}
		sb.Append('}');
		return sb.ToString();
	}
}
